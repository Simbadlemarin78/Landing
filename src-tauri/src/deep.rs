//! Contenu des dossiers : de quoi parle chaque dossier de l'utilisateur.
//!
//! En arrière-plan, on lit quelques documents récents de chaque dossier (8 au plus),
//! on en tire des mots-clés, et on en fait la « signature » du dossier. Le moteur
//! compare ensuite le contenu d'un nouveau fichier à ces signatures : un article sur
//! les drones va naturellement vers le dossier qui contient déjà des notes sur le sujet.
//!
//! - Tout reste sur le PC : seuls des mots-clés sont gardés, dans `content-cache.json`.
//! - Un fichier déjà lu n'est relu que s'il a changé (taille ou date).
//! - Lecture lente et espacée pour ne pas gêner l'utilisateur ; nouvelle passe toutes les 30 min.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use landing_core::engine::folder_signature;
use landing_core::scan::is_cloud_placeholder;
use landing_core::text::keywords;

use crate::state::Core;

/// Documents lus par dossier.
const FILES_PER_FOLDER: usize = 8;
/// Version de la lecture des mots-clés : une entrée d'une version antérieure est relue
/// (2 : accents décomposés des PDF recomposés, ligatures dépliées, mots d'énoncé écartés).
const TERMS_VERSION: u32 = 2;
/// Mots-clés gardés par document.
const TERMS_PER_FILE: usize = 25;
/// Taille maximale d'un document indexé.
const MAX_BYTES: u64 = 20 * 1024 * 1024;
/// Pause entre deux lectures (préserve la machine).
const PAUSE: Duration = Duration::from_millis(30);
const PASS_EVERY: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CacheEntry {
    size: u64,
    mtime: u64,
    /// Mots-clés (racine, poids) ; vide si le document n'a pas de texte lisible.
    terms: Vec<(String, f32)>,
    /// Version de la lecture (absente des caches écrits avant la version 2).
    #[serde(default)]
    v: u32,
}

fn cache_path(core: &Core) -> PathBuf {
    core.paths.read().unwrap().data_dir.join("content-cache.json")
}

fn load_cache(path: &Path) -> HashMap<String, CacheEntry> {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_cache(path: &Path, cache: &HashMap<String, CacheEntry>) {
    if let Ok(bytes) = serde_json::to_vec(cache) {
        if let Err(e) = crate::store::write_atomic(path, &bytes) {
            crate::warn!("cache de contenu non enregistré : {e}");
        }
    }
}

/// Mots-clés d'un texte, au format de la signature.
pub fn terms_of(text: &str, n: usize) -> Vec<(String, f32)> {
    keywords(text, n).into_iter().map(|k| (k.stem, k.weight)).collect()
}

/// Démarre l'indexation du contenu en arrière-plan.
pub fn start(core: Core) {
    std::thread::Builder::new()
        .name("landing-deep".into())
        .spawn(move || {
            while !core.index_ready.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(100));
            }
            // Tout de suite : les signatures déjà connues (cache), sans lire de fichier,
            // pour que les premiers fichiers analysés en profitent.
            if core.settings.lock().unwrap().read_folder_contents {
                warm(&core);
            }
            core.content_ready.store(true, Ordering::SeqCst);
            // Puis la vraie passe, après avoir laissé l'app démarrer tranquillement.
            std::thread::sleep(Duration::from_secs(5));
            loop {
                if core.settings.lock().unwrap().read_folder_contents {
                    run_pass(&core);
                }
                std::thread::sleep(PASS_EVERY);
            }
        })
        .ok();
}

/// Recharge les signatures connues (après réactivation dans les réglages).
pub fn reload_signatures(core: Core) {
    std::thread::spawn(move || warm(&core));
}

/// Signatures des dossiers à partir du cache seul (aucune lecture de fichier).
fn warm(core: &Core) {
    let t = Instant::now();
    let cache = load_cache(&cache_path(core));
    let mut by_folder: HashMap<String, Vec<&CacheEntry>> = HashMap::new();
    for (path, entry) in &cache {
        if entry.terms.is_empty() {
            continue;
        }
        if let Some(parent) = Path::new(path).parent() {
            by_folder.entry(landing_core::scan::path_key(parent)).or_default().push(entry);
        }
    }
    let folders: Vec<PathBuf> = core.index.read().unwrap().folders.iter().map(|f| f.path.clone()).collect();
    let mut signed = 0;
    let mut ci = core.content_index.write().unwrap();
    for folder in folders {
        let Some(entries) = by_folder.get_mut(&landing_core::scan::path_key(&folder)) else { continue };
        entries.sort_by(|a, b| b.mtime.cmp(&a.mtime));
        let sigs: Vec<Vec<(String, f32)>> = entries.iter().take(FILES_PER_FOLDER).map(|e| e.terms.clone()).collect();
        ci.set_folder(&folder, folder_signature(&sigs));
        signed += 1;
    }
    drop(ci);
    crate::info!("contenu des dossiers (cache) : {signed} dossiers décrits en {} ms", t.elapsed().as_millis());
}

fn run_pass(core: &Core) {
    let t = Instant::now();
    let cache_file = cache_path(core);
    let old_cache = load_cache(&cache_file);
    let mut cache: HashMap<String, CacheEntry> = HashMap::new();
    let folders: Vec<(PathBuf, u64)> = {
        let idx = core.index.read().unwrap();
        let mut v: Vec<(PathBuf, u64)> =
            idx.folders.iter().filter(|f| !f.is_code_project && !f.is_generated).map(|f| (f.path.clone(), f.modified_secs)).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1)); // dossiers actifs d'abord
        v
    };
    let (mut read, mut reused, mut signed) = (0usize, 0usize, 0usize);

    for (folder, _) in folders {
        let Ok(rd) = std::fs::read_dir(&folder) else { continue };
        let mut docs: Vec<(PathBuf, u64, u64)> = rd
            .flatten()
            .filter_map(|e| {
                let md = e.metadata().ok()?;
                let p = e.path();
                let ext = p.extension()?.to_string_lossy().to_lowercase();
                let ok = md.is_file()
                    && md.len() > 0
                    && md.len() <= MAX_BYTES
                    && !is_cloud_placeholder(&md)
                    && crate::content::readable_for_index(&ext)
                    && !landing_core::download::is_ignored_name(&e.file_name().to_string_lossy());
                let mtime = md.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs();
                ok.then_some((p, md.len(), mtime))
            })
            .collect();
        docs.sort_by(|a, b| b.2.cmp(&a.2));
        docs.truncate(FILES_PER_FOLDER);
        if docs.is_empty() {
            continue;
        }

        let mut sigs: Vec<Vec<(String, f32)>> = Vec::new();
        for (path, size, mtime) in docs {
            let key = path.to_string_lossy().into_owned();
            let entry = match old_cache.get(&key) {
                Some(c) if c.size == size && c.mtime == mtime && c.v == TERMS_VERSION => {
                    reused += 1;
                    c.clone()
                }
                _ => {
                    let terms = crate::content::read_with_timeout(path.clone(), Duration::from_secs(8))
                        .map(|x| terms_of(&x.text, TERMS_PER_FILE))
                        .unwrap_or_default();
                    read += 1;
                    std::thread::sleep(PAUSE);
                    CacheEntry { size, mtime, terms, v: TERMS_VERSION }
                }
            };
            if !entry.terms.is_empty() {
                sigs.push(entry.terms.clone());
            }
            cache.insert(key, entry);
            if read > 0 && read % 50 == 0 {
                save_cache(&cache_file, &merged(&old_cache, &cache));
            }
        }
        if !sigs.is_empty() {
            core.content_index.write().unwrap().set_folder(&folder, folder_signature(&sigs));
            signed += 1;
        }
    }
    save_cache(&cache_file, &cache);
    crate::info!(
        "contenu des dossiers : {signed} dossiers décrits, {read} documents lus, {reused} déjà connus, {} s",
        t.elapsed().as_secs()
    );
}

/// Cache intermédiaire : nouvelles entrées + anciennes non encore revisitées.
fn merged(old: &HashMap<String, CacheEntry>, new: &HashMap<String, CacheEntry>) -> HashMap<String, CacheEntry> {
    let mut m = old.clone();
    m.extend(new.iter().map(|(k, v)| (k.clone(), v.clone())));
    m
}
