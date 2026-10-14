//! État de l'application : file d'attente, index, apprentissage, historique.
//!
//! Ordre de verrouillage (pour éviter tout interblocage) :
//! `settings` → `queue` → `history` → `learned` → `index`. Les verrous sont tenus le
//! moins longtemps possible et jamais pendant une opération de fichier longue.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::{AppHandle, Emitter};

use landing_core::engine::{self, ContentIndex, FileSignals, Learned, Reason};
use landing_core::extract::Extracted;
use landing_core::fsops;
use landing_core::kind::FileKind;
use landing_core::naming::{propose_names, sanitize_component, split_name, NameContext};
use landing_core::rules::{self, Observation, Trigger};
use landing_core::scan::{self, FolderIndex, Root, RootRole, ScanOptions};
use landing_core::sensitive;
use landing_core::text::{keywords, stems, Keyword};
use landing_core::zone;

use crate::platform;
use crate::store::{Action, History, HistoryEntry, RuleRecord, RulesFile, Settings, CHOICE_RULE};

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Dossiers de l'utilisateur et de l'application.
#[derive(Debug, Clone)]
pub struct KnownPaths {
    pub downloads: PathBuf,
    pub data_dir: PathBuf,
    pub roots: Vec<Root>,
}

impl KnownPaths {
    pub fn detect(data_dir: PathBuf, extra_roots: &[String]) -> KnownPaths {
        let home = dirs::home_dir().unwrap_or_default();
        let downloads = dirs::download_dir().unwrap_or_else(|| home.join("Downloads"));
        let mut roots: Vec<Root> = Vec::new();
        let mut push = |p: Option<PathBuf>, role: RootRole| {
            if let Some(p) = p {
                if p.is_dir() && !roots.iter().any(|r| fsops::same_path(&r.path, &p)) {
                    roots.push(Root { path: p, role });
                }
            }
        };
        push(dirs::document_dir(), RootRole::Documents);
        push(dirs::desktop_dir(), RootRole::Desktop);
        push(dirs::picture_dir(), RootRole::Pictures);
        push(dirs::video_dir(), RootRole::Videos);
        push(dirs::audio_dir(), RootRole::Music);
        for var in ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
            push(std::env::var_os(var).map(PathBuf::from), RootRole::Cloud);
        }
        push(Some(home.join("Dropbox")), RootRole::Cloud);
        push(Some(home.join("Google Drive")), RootRole::Cloud);
        for r in extra_roots {
            push(Some(PathBuf::from(r)), RootRole::Custom);
        }
        KnownPaths { downloads, data_dir, roots }
    }
}

// ---------------------------------------------------------------------------
// Vues envoyées à l'interface
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReasonView {
    pub id: String,
    pub detail: Option<String>,
    /// Nombre de fichiers concernés (même source).
    pub count: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderChoice {
    pub path: String,
    /// Nom du dossier.
    pub label: String,
    /// Chemin lisible des parents : `Documents › HEC › Cours`.
    pub trail: String,
    pub reasons: Vec<ReasonView>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewFolderChoice {
    pub parent: String,
    pub parent_trail: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum ItemStatus {
    Ready,
    /// Fichier verrouillé par une autre application : nouvel essai automatique.
    Waiting,
    Error,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingItem {
    pub id: String,
    pub path: String,
    pub file_name: String,
    pub stem: String,
    pub ext: String,
    pub kind: String,
    pub size: u64,
    pub host: Option<String>,
    pub detected_at: u64,
    /// Mis de côté (« plus tard ») : n'apparaît plus spontanément.
    pub deferred: bool,
    pub names: Vec<String>,
    pub folders: Vec<FolderChoice>,
    pub new_folder: Option<NewFolderChoice>,
    pub confident: bool,
    pub sensitive: Option<String>,
    pub duplicate_of: Option<String>,
    pub status: ItemStatus,
    pub message: Option<String>,
    /// Lecture du contenu : `reading` (en cours), `done` (lu), `none` (illisible ou non pris en charge).
    pub content_status: String,
    /// Clés de source, pour l'historique et l'apprentissage.
    #[serde(skip)]
    pub sources: Vec<String>,
    /// Mots-clés du contenu (racine, poids) ; vide pour un document sensible.
    #[serde(skip)]
    pub keywords: Vec<(String, f32)>,
    /// Ce qu'on sait du contenu, gardé en mémoire seulement : de quoi recalculer les
    /// propositions après chaque rangement, sans relire le fichier.
    #[serde(skip)]
    pub signals: ItemSignals,
}

/// Contenu, titre et années d'un fichier en attente (jamais écrits sur le disque).
#[derive(Debug, Clone, Default)]
pub struct ItemSignals {
    pub content: Vec<Keyword>,
    pub title: Option<String>,
    pub years: Vec<u32>,
}

/// Temps accordé à la lecture du contenu avant d'afficher la fenêtre. Au-delà, la
/// fenêtre s'affiche et les propositions se mettent à jour quand la lecture finit.
const CONTENT_BUDGET: Duration = Duration::from_millis(350);

/// Règle proposée après un rangement, en attente de la réponse de l'utilisateur.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleProposalView {
    pub key: String,
    /// `page`, `source` ou `word`.
    pub kind: String,
    /// Le site, ou le mot tel qu'écrit dans le nom du fichier.
    pub label: String,
    pub ext: Option<String>,
    pub folder: String,
    pub folder_label: String,
    pub count: usize,
}

/// Fichier rangé par une règle automatique (notification avec « Annuler »).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoFiled {
    pub entry_id: String,
    pub name: String,
    pub folder_label: String,
    pub trail: String,
    pub rule_id: String,
    pub rule_label: String,
    pub rule_kind: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueChanged {
    /// `arrival` : nouveau fichier ; `update` : mise à jour ; `open` : ouverture demandée.
    pub reason: String,
    pub count: usize,
}

// ---------------------------------------------------------------------------
// Cœur
// ---------------------------------------------------------------------------

pub struct AppCore {
    pub app: AppHandle,
    pub paths: RwLock<KnownPaths>,
    pub settings: Mutex<Settings>,
    pub queue: Mutex<Vec<PendingItem>>,
    pub history: Mutex<History>,
    pub learned: RwLock<Learned>,
    pub index: RwLock<FolderIndex>,
    pub index_ready: AtomicBool,
    /// Signatures de contenu des dossiers chargées (depuis le cache, au démarrage).
    pub content_ready: AtomicBool,
    /// Signature de contenu de chaque dossier (voir `deep.rs`).
    pub content_index: RwLock<ContentIndex>,
    /// Chemins que l'app vient d'écrire elle-même (annulation) : à ne pas reproposer.
    self_written: Mutex<HashMap<String, Instant>>,
    /// Fichiers laissés volontairement dans Téléchargements : à ne pas reproposer.
    pub dismissed: Mutex<HashSet<String>>,
    /// Règles automatiques acceptées et propositions refusées.
    pub rules: Mutex<RulesFile>,
    /// Règles proposées, en attente d'une réponse (clé du déclencheur → proposition).
    pub proposals: Mutex<HashMap<String, RuleProposalView>>,
    /// Grand ménage de Téléchargements en cours.
    pub tidying: AtomicBool,
    next_id: AtomicU64,
}

pub type Core = Arc<AppCore>;

fn key(p: &Path) -> String {
    scan::path_key(p)
}

impl AppCore {
    pub fn new(app: AppHandle, paths: KnownPaths, settings: Settings, history: History) -> Core {
        let learned = Learned::from_events(&history.learn_events());
        let rules = RulesFile::load(&paths.data_dir.join("rules.json"));
        Arc::new(AppCore {
            app,
            paths: RwLock::new(paths),
            settings: Mutex::new(settings),
            queue: Mutex::new(Vec::new()),
            history: Mutex::new(history),
            learned: RwLock::new(learned),
            index: RwLock::new(FolderIndex::default()),
            index_ready: AtomicBool::new(false),
            content_ready: AtomicBool::new(false),
            content_index: RwLock::new(ContentIndex::default()),
            self_written: Mutex::new(HashMap::new()),
            dismissed: Mutex::new(HashSet::new()),
            rules: Mutex::new(rules),
            proposals: Mutex::new(HashMap::new()),
            tidying: AtomicBool::new(false),
            next_id: AtomicU64::new(1),
        })
    }

    pub fn settings_path(&self) -> PathBuf {
        self.paths.read().unwrap().data_dir.join("settings.json")
    }

    pub fn rules_path(&self) -> PathBuf {
        self.paths.read().unwrap().data_dir.join("rules.json")
    }

    pub fn queue_path(&self) -> PathBuf {
        self.paths.read().unwrap().data_dir.join("queue.json")
    }

    pub fn downloads(&self) -> PathBuf {
        self.paths.read().unwrap().downloads.clone()
    }

    pub fn is_paused(&self) -> bool {
        self.settings.lock().unwrap().paused
    }

    /// (Ré)indexe les dossiers de l'utilisateur. Appelé au démarrage puis périodiquement.
    pub fn rebuild_index(&self) {
        let (roots, excluded) = {
            let p = self.paths.read().unwrap();
            (p.roots.clone(), vec![p.downloads.clone(), p.data_dir.clone()])
        };
        let t = Instant::now();
        let idx = scan::scan(&roots, &ScanOptions { excluded, ..Default::default() });
        crate::info!(
            "index : {} dossiers, {} racines, {} ms",
            idx.folders.len(),
            idx.roots.len(),
            t.elapsed().as_millis()
        );
        *self.index.write().unwrap() = idx;
        self.index_ready.store(true, Ordering::SeqCst);
    }

    /// Relit les racines (après un changement dans les réglages) et réindexe.
    pub fn reload_roots(self: &Arc<Self>) {
        let extra = self.settings.lock().unwrap().extra_roots.clone();
        let data_dir = self.paths.read().unwrap().data_dir.clone();
        let fresh = KnownPaths::detect(data_dir, &extra);
        *self.paths.write().unwrap() = fresh;
        let core = self.clone();
        std::thread::spawn(move || core.rebuild_index());
    }

    pub fn rebuild_learned(&self) {
        let events = self.history.lock().unwrap().learn_events();
        *self.learned.write().unwrap() = Learned::from_events(&events);
    }

    /// Note qu'on vient d'écrire ce chemin : le surveillant ne doit pas le reproposer.
    pub fn mark_self_written(&self, p: &Path) {
        let mut m = self.self_written.lock().unwrap();
        m.retain(|_, t| t.elapsed() < Duration::from_secs(120));
        m.insert(key(p), Instant::now());
    }

    pub fn is_self_written(&self, p: &Path) -> bool {
        let m = self.self_written.lock().unwrap();
        m.get(&key(p)).map(|t| t.elapsed() < Duration::from_secs(120)).unwrap_or(false)
    }

    pub fn is_queued(&self, p: &Path) -> bool {
        let k = key(p);
        self.queue.lock().unwrap().iter().any(|i| key(Path::new(&i.path)) == k)
    }

    pub fn is_dismissed(&self, p: &Path) -> bool {
        self.dismissed.lock().unwrap().contains(&key(p))
    }

    /// Fichiers qui traînent dans Téléchargements (hors file, hors fichiers laissés
    /// exprès, hors téléchargements en cours), du plus récent au plus ancien.
    pub fn waiting_downloads(&self) -> Vec<PathBuf> {
        let dir = self.downloads();
        let mut files: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(&dir)
            .map(|rd| {
                rd.flatten()
                    .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
                    .filter(|e| !landing_core::download::is_ignored_name(&e.file_name().to_string_lossy()))
                    .filter_map(|e| e.metadata().ok().and_then(|m| m.modified().ok()).map(|t| (t, e.path())))
                    .collect()
            })
            .unwrap_or_default();
        files.sort_by(|a, b| b.0.cmp(&a.0));
        // Un seul passage sur la file (elle peut compter des centaines de fichiers).
        let queued: HashSet<String> = self.queue.lock().unwrap().iter().map(|i| key(Path::new(&i.path))).collect();
        let dismissed = self.dismissed.lock().unwrap().clone();
        files
            .into_iter()
            .map(|(_, p)| p)
            .filter(|p| {
                let k = key(p);
                !queued.contains(&k) && !dismissed.contains(&k)
            })
            .collect()
    }

    // -----------------------------------------------------------------------
    // Analyse d'un fichier arrivé
    // -----------------------------------------------------------------------

    /// Analyse un fichier et l'ajoute à la file. La fenêtre s'affiche tout de suite ;
    /// si la lecture du contenu dépasse [`CONTENT_BUDGET`], les propositions sont
    /// mises à jour dès qu'elle se termine.
    pub fn analyze_and_enqueue(self: &Arc<Self>, path: &Path, reason: &str, deferred: bool) {
        let t = Instant::now();
        let Some((mut item, mut pending)) = self.analyze(path) else { return };
        // Règle automatique acceptée par l'utilisateur : seulement pour un nouveau
        // téléchargement. On prend le temps de lire le contenu (meilleur nom), il n'y a
        // pas de fenêtre à afficher vite.
        if reason == "arrival" && !deferred {
            if let Some(rule) = self.rule_for(&item) {
                if let Some(rx) = pending.take() {
                    let extracted = rx.recv_timeout(Duration::from_secs(4)).ok().flatten();
                    item.content_status = if extracted.is_some() { "done" } else { "none" }.to_string();
                    self.fill(&mut item, extracted.as_ref());
                }
                if self.auto_file(&item, &rule) {
                    return;
                }
            }
        }
        item.deferred = deferred;
        let id = item.id.clone();
        crate::info!(
            "analyse {} ms : {} (site : {}, contenu : {}, {} mots-clés)",
            t.elapsed().as_millis(),
            item.file_name,
            item.host.as_deref().unwrap_or("inconnu"),
            item.content_status,
            item.keywords.len()
        );
        self.enqueue(item, reason);
        if let Some(rx) = pending {
            let core = self.clone();
            std::thread::spawn(move || {
                let t = Instant::now();
                let extracted = rx.recv_timeout(Duration::from_secs(15)).ok().flatten();
                crate::info!("contenu lu après {} ms ({})", t.elapsed().as_millis() + CONTENT_BUDGET.as_millis(), if extracted.is_some() { "ok" } else { "illisible" });
                core.apply_content(&id, extracted);
            });
        }
    }

    /// Première analyse : métadonnées, source, et contenu s'il est lu à temps.
    fn analyze(&self, path: &Path) -> Option<(PendingItem, Option<Receiver<Option<Extracted>>>)> {
        let md = std::fs::metadata(path).ok()?;
        if !md.is_file() {
            return None;
        }
        // On attend l'index (et les signatures de contenu en cache) quelques secondes au
        // démarrage, pour des propositions utiles.
        let start = Instant::now();
        while !(self.index_ready.load(Ordering::SeqCst) && self.content_ready.load(Ordering::SeqCst)) && start.elapsed() < Duration::from_secs(8) {
            std::thread::sleep(Duration::from_millis(50));
        }

        let file_name = path.file_name()?.to_string_lossy().into_owned();
        let (stem, ext) = split_name(&file_name);
        let kind = FileKind::from_ext(&ext);
        let zone_info = platform::read_zone(path);
        let host = zone_info.best_host();
        let sources = zone::source_keys(&zone_info);

        // Lecture du contenu en parallèle, dans la limite du budget.
        let (extracted, pending) = if crate::content::readable(&ext) {
            let rx = crate::content::read_async(path.to_path_buf());
            match rx.recv_timeout(CONTENT_BUDGET) {
                Ok(x) => (x, None),
                Err(RecvTimeoutError::Timeout) => (None, Some(rx)),
                Err(RecvTimeoutError::Disconnected) => (None, None),
            }
        } else {
            (None, None)
        };
        let content_status = if pending.is_some() {
            "reading"
        } else if extracted.is_some() {
            "done"
        } else {
            "none"
        };

        let mut item = PendingItem {
            id: format!("f{}", self.next_id.fetch_add(1, Ordering::SeqCst)),
            path: path.to_string_lossy().into_owned(),
            file_name,
            stem,
            ext,
            kind: kind.id().to_string(),
            size: md.len(),
            host,
            detected_at: now_ms(),
            deferred: false,
            names: Vec::new(),
            folders: Vec::new(),
            new_folder: None,
            confident: false,
            sensitive: None,
            duplicate_of: None,
            status: ItemStatus::Ready,
            message: None,
            content_status: content_status.to_string(),
            sources,
            keywords: Vec::new(),
            signals: ItemSignals::default(),
        };
        self.fill(&mut item, extracted.as_ref());
        Some((item, pending))
    }

    /// Noms, sensibilité et dossiers proposés, avec le contenu s'il est connu.
    fn fill(&self, item: &mut PendingItem, extracted: Option<&Extracted>) {
        let content: Vec<Keyword> = extracted.map(|x| keywords(&x.text, 30)).unwrap_or_default();
        let ctx = name_context(item.host.clone(), extracted, &content);
        item.names = propose_names(&item.file_name, &ctx);
        item.sensitive = sensitive::assess(&item.file_name, extracted.map(|x| x.text.as_str())).map(|r| r.id().to_string());
        // Un document sensible n'est jamais résumé, même localement, dans l'historique.
        item.keywords = if item.sensitive.is_some() {
            Vec::new()
        } else {
            content.iter().take(15).map(|k| (k.stem.clone(), k.weight)).collect()
        };
        item.signals = ItemSignals {
            content,
            title: landing_core::naming::best_title(&item.file_name, &ctx),
            years: extracted.map(|x| landing_core::text::years_in_text(&x.text)).unwrap_or_default(),
        };
        self.place(item);
    }

    /// Tout ce que le moteur sait d'un fichier en attente.
    fn signals_of(item: &PendingItem) -> FileSignals {
        FileSignals::new(&item.file_name, item.host.as_deref())
            .with_sources(item.sources.clone())
            .with_content(item.signals.content.clone())
            .with_title(item.signals.title.as_deref())
            .with_text_years(item.signals.years.clone())
    }

    /// Indices du moteur pour des dossiers précis (sous-dossiers ouverts dans la fenêtre).
    pub fn rate_folders(&self, item: &PendingItem, paths: &[PathBuf]) -> Vec<(f32, f32)> {
        let signals = Self::signals_of(item);
        let learned = self.learned.read().unwrap();
        let index = self.index.read().unwrap();
        let content_index = self.content_index.read().unwrap();
        engine::rate_folders(&index, &learned, &content_index, &signals, paths, now_ms() / 1000)
    }

    /// Dossiers proposés, d'après ce qu'on sait du fichier et ce que l'app a appris.
    fn place(&self, item: &mut PendingItem) {
        let signals = Self::signals_of(item);
        let learned = self.learned.read().unwrap();
        let index = self.index.read().unwrap();
        let content_index = self.content_index.read().unwrap();
        let s = engine::suggest(&index, &learned, &content_index, &signals, now_ms() / 1000, 3);
        if cfg!(debug_assertions) {
            let top: Vec<String> = s
                .folders
                .iter()
                .map(|f| format!("{} ({:.2})", f.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), f.evidence))
                .collect();
            crate::info!("propositions pour {} : {} ; noms : {:?}", item.file_name, top.join(", "), item.names);
        }
        let words = original_words(&item.stem);
        item.folders = s.folders.iter().map(|f| folder_choice(&index, &f.path, &f.reasons, &words)).collect();
        item.new_folder = s.new_folder.map(|nf| NewFolderChoice {
            parent_trail: trail_of(&index, &nf.parent, true),
            parent: nf.parent.to_string_lossy().into_owned(),
            name: nf.name,
        });
        item.confident = s.confident;
    }

    /// Après un rangement, l'app en sait plus (un dossier créé, une habitude) : les
    /// propositions des fichiers encore en attente sont recalculées en arrière-plan.
    /// Pendant un grand ménage, le centième fichier profite des 99 premiers rangements.
    pub fn refresh_suggestions(self: &Arc<Self>) {
        static GENERATION: AtomicU64 = AtomicU64::new(0);
        let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
        let core = self.clone();
        std::thread::Builder::new()
            .name("landing-refresh".into())
            .spawn(move || {
                let t = Instant::now();
                let ids: Vec<String> = core.queue.lock().unwrap().iter().filter(|i| i.status == ItemStatus::Ready).map(|i| i.id.clone()).collect();
                let mut changed = 0usize;
                for (n, id) in ids.iter().enumerate() {
                    // Un rangement plus récent a relancé le calcul : on lui laisse la place.
                    if GENERATION.load(Ordering::SeqCst) != generation {
                        return;
                    }
                    let Some(mut item) = core.item(id) else { continue };
                    let before: Vec<String> = item.folders.iter().map(|f| f.path.clone()).collect();
                    let new_before = item.new_folder.as_ref().map(|nf| nf.name.clone());
                    core.place(&mut item);
                    let after: Vec<String> = item.folders.iter().map(|f| f.path.clone()).collect();
                    if after != before || item.new_folder.as_ref().map(|nf| nf.name.clone()) != new_before {
                        core.update_item(id, |slot| {
                            slot.folders = item.folders.clone();
                            slot.new_folder = item.new_folder.clone();
                            slot.confident = item.confident;
                        });
                        changed += 1;
                    }
                    // Les premiers fichiers de la file (ceux qu'on va voir) sont mis à jour tout de suite.
                    if n == 4 && changed > 0 {
                        core.queue_changed("update");
                    }
                }
                if changed > 0 {
                    core.queue_changed("update");
                }
                if !ids.is_empty() {
                    crate::info!("propositions recalculées : {changed} sur {} fichiers en {} ms", ids.len(), t.elapsed().as_millis());
                }
            })
            .ok();
    }

    /// Seconde passe, quand le contenu a fini d'être lu.
    fn apply_content(&self, id: &str, extracted: Option<Extracted>) {
        let Some(mut item) = self.item(id) else { return };
        item.content_status = if extracted.is_some() { "done" } else { "none" }.to_string();
        self.fill(&mut item, extracted.as_ref());
        let replaced = {
            let mut q = self.queue.lock().unwrap();
            match q.iter_mut().find(|i| i.id == id) {
                Some(slot) => {
                    // On garde l'état de l'élément (mis de côté, en attente, doublon…).
                    item.deferred = slot.deferred;
                    item.status = slot.status.clone();
                    item.message = slot.message.clone();
                    item.duplicate_of = slot.duplicate_of.clone();
                    *slot = item;
                    true
                }
                None => false,
            }
        };
        if replaced {
            self.queue_changed("content");
        }
    }

    /// Cherche si un fichier identique existe déjà chez l'utilisateur.
    pub fn find_duplicate(&self, path: &Path, size: u64) -> Option<PathBuf> {
        if size == 0 || size > 2_000_000_000 {
            return None;
        }
        let mut candidates: Vec<PathBuf> = self.index.read().unwrap().same_size(size).iter().take(8).cloned().collect();
        // Copies dans Téléchargements même (le même fichier téléchargé deux fois : « x (1).pdf »).
        if let Ok(rd) = std::fs::read_dir(self.downloads()) {
            candidates.extend(
                rd.flatten()
                    .filter(|e| e.metadata().map(|m| m.is_file() && m.len() == size).unwrap_or(false))
                    .map(|e| e.path())
                    .filter(|p| !landing_core::download::is_ignored_name(&p.file_name().unwrap_or_default().to_string_lossy()))
                    .take(8),
            );
        }
        candidates
            .into_iter()
            .filter(|c| !fsops::same_path(c, path) && c.exists())
            .find(|c| fsops::files_identical(path, c).unwrap_or(false))
    }

    /// Ajoute un fichier à la file et prévient l'interface.
    pub fn enqueue(self: &Arc<Self>, item: PendingItem, reason: &str) {
        let path = PathBuf::from(&item.path);
        let (id, size) = (item.id.clone(), item.size);
        {
            let mut q = self.queue.lock().unwrap();
            if q.iter().any(|i| key(Path::new(&i.path)) == key(&path)) {
                return;
            }
            q.push(item);
        }
        crate::info!("arrivée : {} ({id})", path.display());
        self.queue_changed(reason);

        // Doublon : vérifié en arrière-plan pour ne pas retarder la fenêtre.
        let core = self.clone();
        std::thread::spawn(move || {
            if let Some(dup) = core.find_duplicate(&path, size) {
                let mut changed = false;
                if let Some(i) = core.queue.lock().unwrap().iter_mut().find(|i| i.id == id) {
                    i.duplicate_of = Some(dup.to_string_lossy().into_owned());
                    changed = true;
                }
                if changed {
                    core.queue_changed("update");
                }
            }
        });
    }

    /// Enregistre la file, met à jour l'icône et prévient les fenêtres.
    pub fn queue_changed(&self, reason: &str) {
        // L'interface d'abord (la fenêtre doit s'afficher vite), l'écriture ensuite.
        let count = self.queue.lock().unwrap().len();
        let _ = self.app.emit("queue-changed", QueueChanged { reason: reason.to_string(), count });
        crate::tray::update(&self.app, count, self.is_paused());
        // Une seule écriture à la fois, et toujours de l'état le plus récent : l'instantané
        // est pris une fois le tour d'écriture obtenu.
        static SAVING: Mutex<()> = Mutex::new(());
        let _turn = SAVING.lock().unwrap_or_else(|e| e.into_inner());
        let paths: Vec<String> = self.queue.lock().unwrap().iter().map(|i| i.path.clone()).collect();
        crate::store::save_queue(&self.queue_path(), &paths);
    }

    pub fn remove_item(&self, id: &str) -> Option<PendingItem> {
        let mut q = self.queue.lock().unwrap();
        let pos = q.iter().position(|i| i.id == id)?;
        Some(q.remove(pos))
    }

    pub fn item(&self, id: &str) -> Option<PendingItem> {
        self.queue.lock().unwrap().iter().find(|i| i.id == id).cloned()
    }

    pub fn update_item(&self, id: &str, f: impl FnOnce(&mut PendingItem)) {
        if let Some(i) = self.queue.lock().unwrap().iter_mut().find(|i| i.id == id) {
            f(i);
        }
    }

    // -----------------------------------------------------------------------
    // Rangement réussi
    // -----------------------------------------------------------------------

    /// Enregistre un rangement réussi : historique, apprentissage, index, interface.
    /// Renvoie l'identifiant de l'entrée d'historique (pour « Annuler »).
    pub fn record_success(
        self: &Arc<Self>,
        item: &PendingItem,
        final_path: &Path,
        action: Action,
        choice: i32,
        name: &str,
        rule: Option<String>,
    ) -> String {
        self.remove_item(&item.id);
        let entry_id = format!("h{}-{}", now_ms(), &item.id);
        let entry = HistoryEntry {
            id: entry_id.clone(),
            ts: now_ms(),
            action,
            from: item.path.clone(),
            to: Some(final_path.to_string_lossy().into_owned()),
            host: item.host.clone(),
            size: item.size,
            choice,
            first_name: item.names.first().map(|n| n == name).unwrap_or(false),
            undone_at: None,
            sources: item.sources.clone(),
            keywords: item.keywords.iter().map(|(s, _)| s.clone()).collect(),
            rule,
        };
        let event = entry.learn_event();
        // Le contenu de ce fichier enrichit la description du dossier choisi.
        if let Some(folder) = final_path.parent() {
            self.content_index.write().unwrap().blend(folder, &item.keywords, 0.25);
        }
        self.history.lock().unwrap().add(entry);
        if let Some(ev) = event {
            self.learned.write().unwrap().add(&ev);
        }
        if let (Some(folder), Some(fname)) = (final_path.parent(), final_path.file_name()) {
            self.index.write().unwrap().record_file(folder, &fname.to_string_lossy(), item.size, now_ms() / 1000);
        }
        crate::info!("rangé : {} → {}", item.file_name, final_path.display());
        self.queue_changed("update");
        let _ = self.app.emit("history-changed", ());
        self.refresh_suggestions();
        entry_id
    }

    // -----------------------------------------------------------------------
    // Règles automatiques
    // -----------------------------------------------------------------------

    fn observation_of(item: &PendingItem, folder: PathBuf) -> Observation {
        Observation { folder, sources: item.sources.clone(), name_stems: stems(&item.stem), ext: item.ext.to_lowercase() }
    }

    /// Règle active qui s'applique à ce fichier (jamais pour un installeur, une
    /// archive ou un fichier déjà présent ailleurs : ceux-là passent par la fenêtre).
    fn rule_for(&self, item: &PendingItem) -> Option<RuleRecord> {
        if matches!(item.kind.as_str(), "installer" | "archive") {
            return None;
        }
        let obs = Self::observation_of(item, PathBuf::new());
        let record = {
            let file = self.rules.lock().unwrap();
            let active = file.active();
            let hit = rules::matching(&active, &obs)?;
            file.rules.iter().find(|r| r.id == hit.id)?.clone()
        };
        if !Path::new(&record.folder).is_dir() {
            crate::warn!("règle {} : le dossier n'existe plus ({})", record.label, record.folder);
            return None;
        }
        if self.find_duplicate(Path::new(&item.path), item.size).is_some() {
            return None;
        }
        Some(record)
    }

    /// Range le fichier selon la règle et prévient l'utilisateur. Faux si le
    /// déplacement échoue (fichier encore ouvert…) : il passe alors par la fenêtre.
    fn auto_file(self: &Arc<Self>, item: &PendingItem, rule: &RuleRecord) -> bool {
        let wanted = item.names.first().map(|n| sanitize_component(n)).unwrap_or_default();
        let name = if wanted.is_empty() { sanitize_component(&item.stem) } else { wanted };
        if name.is_empty() {
            return false;
        }
        let folder = PathBuf::from(&rule.folder);
        match fsops::move_no_clobber(Path::new(&item.path), &folder, &name, &item.ext) {
            Ok(final_path) => {
                crate::info!("règle « {} » appliquée", rule.label);
                let entry_id = self.record_success(item, &final_path, Action::Move, CHOICE_RULE, &name, Some(rule.id.clone()));
                {
                    let mut file = self.rules.lock().unwrap();
                    if let Some(r) = file.rules.iter_mut().find(|r| r.id == rule.id) {
                        r.applied += 1;
                        r.last_applied = Some(now_ms());
                    }
                    file.save(&self.rules_path());
                }
                let (trail, label) = {
                    let index = self.index.read().unwrap();
                    (trail_of(&index, &folder, false), folder_label(&index, &folder))
                };
                let info = AutoFiled {
                    entry_id,
                    name: final_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                    folder_label: label,
                    trail,
                    rule_id: rule.id.clone(),
                    rule_label: rule.label.clone(),
                    rule_kind: rule_kind(&rule.trigger).to_string(),
                };
                let _ = self.app.emit("auto-filed", info);
                let _ = self.app.emit("rules-changed", ());
                true
            }
            Err(e) => {
                crate::info!("règle « {} » non appliquée à {} : {e}", rule.label, item.file_name);
                false
            }
        }
    }

    /// Après un rangement à la main : faut-il proposer une règle ?
    pub fn rule_proposal_after(&self, item: &PendingItem, final_path: &Path) -> Option<RuleProposalView> {
        let folder = final_path.parent()?.to_path_buf();
        let latest = Self::observation_of(item, folder.clone());
        let history = self.history.lock().unwrap().rule_observations();
        let known = self.rules.lock().unwrap().known_keys();
        let p = rules::propose(&history, &latest, &known)?;
        let key = p.trigger.key();
        let (label, ext) = match &p.trigger {
            Trigger::Source(k) => (source_label(k), None),
            Trigger::NameWord { stem, ext } => (original_words(&item.stem).get(stem).cloned().unwrap_or_else(|| stem.clone()), Some(ext.clone())),
        };
        let view = RuleProposalView {
            kind: rule_kind(&key).to_string(),
            key: key.clone(),
            label,
            ext,
            folder: folder.to_string_lossy().into_owned(),
            folder_label: folder_label(&self.index.read().unwrap(), &folder),
            count: p.count,
        };
        crate::info!("règle proposée : {} → {}", key, folder.display());
        self.proposals.lock().unwrap().insert(key, view.clone());
        Some(view)
    }
}

/// `page`, `source` ou `word`, d'après la clé du déclencheur.
pub fn rule_kind(key: &str) -> &'static str {
    if key.starts_with("src:page:") {
        "page"
    } else if key.starts_with("src:") {
        "source"
    } else {
        "word"
    }
}

/// Site lisible d'une clé de source : `host:particulier.edf.fr` → `particulier.edf.fr`.
pub fn source_label(key: &str) -> String {
    let value = key.split_once(':').map(|(_, v)| v).unwrap_or(key);
    value.split('/').next().unwrap_or(value).trim_start_matches("www.").to_string()
}

/// Chemin lisible d'un dossier : `Documents › HEC › Cours` (parents seulement si `include_self` est faux).
pub fn trail_of(index: &FolderIndex, folder: &Path, include_self: bool) -> String {
    let root = index
        .roots
        .iter()
        .filter(|r| fsops::is_inside(folder, &r.path))
        .max_by_key(|r| r.path.as_os_str().len());
    let mut parts: Vec<String> = Vec::new();
    match root {
        Some(r) => {
            parts.push(root_label(r));
            if let Ok(rel) = folder.strip_prefix(&r.path) {
                parts.extend(rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()));
            }
        }
        None => {
            parts.extend(folder.components().filter_map(|c| match c {
                std::path::Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
                std::path::Component::Prefix(p) => Some(p.as_os_str().to_string_lossy().into_owned()),
                _ => None,
            }));
        }
    }
    if !include_self && parts.len() > 1 {
        parts.pop();
    } else if !include_self {
        return String::new();
    }
    parts.join(" › ")
}

/// Nom affiché d'un dossier : celui de l'Explorateur pour une racine (« Bureau »),
/// son nom sinon.
pub fn folder_label(index: &FolderIndex, path: &Path) -> String {
    if let Some(r) = index.roots.iter().find(|r| fsops::same_path(&r.path, path)) {
        return root_label(r);
    }
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string())
}

/// Nom d'une racine tel que l'Explorateur l'affiche : « Bureau », pas « Desktop ».
pub fn root_label(r: &Root) -> String {
    let fr = crate::lang() == "fr";
    let named = |fr_name: &str, en_name: &str| if fr { fr_name.to_string() } else { en_name.to_string() };
    let folder = r.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| r.path.display().to_string());
    // Seulement si le dossier porte son nom standard (sinon c'est un choix de l'utilisateur).
    let standard = |n: &str| folder.eq_ignore_ascii_case(n);
    match r.role {
        RootRole::Desktop if standard("Desktop") => named("Bureau", "Desktop"),
        RootRole::Pictures if standard("Pictures") => named("Images", "Pictures"),
        RootRole::Videos if standard("Videos") => named("Vidéos", "Videos"),
        RootRole::Music if standard("Music") => named("Musique", "Music"),
        RootRole::Documents if standard("Documents") => named("Documents", "Documents"),
        _ => folder,
    }
}

/// Contexte de nommage : site, titre déclaré, titre déduit du texte, mots-clés.
fn name_context(host: Option<String>, extracted: Option<&Extracted>, content: &[Keyword]) -> NameContext {
    NameContext {
        host,
        document_title: extracted.and_then(|x| x.title.clone().filter(|t| landing_core::naming::title_fits_text(t, &x.text))),
        content_title: extracted.and_then(|x| landing_core::naming::title_from_text(&x.text)),
        keywords: content.iter().take(3).map(|k| k.word.clone()).collect(),
    }
}

impl AppCore {
    /// Diagnostic complet d'un fichier (versions de développement) : source, contenu,
    /// noms, et détail du score des 8 meilleurs dossiers.
    pub fn explain(&self, path: &Path) -> String {
        use std::fmt::Write;
        let mut out = String::new();
        let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let _ = writeln!(out, "fichier : {}", path.display());
        let zone_raw = platform::read_zone_raw(path);
        let _ = writeln!(out, "marque du Web : {}", zone_raw.as_deref().map(|z| z.replace(['\r', '\n'], " | ")).unwrap_or_else(|| "absente".into()));
        let zone_info = platform::read_zone(path);
        let sources = zone::source_keys(&zone_info);
        let _ = writeln!(out, "sources : {sources:?}");
        match std::fs::metadata(path) {
            Ok(md) => {
                let _ = writeln!(
                    out,
                    "taille : {} octets, attributs : 0x{:x}, dans le cloud : {}",
                    md.len(),
                    landing_core::scan::raw_attributes(&md),
                    landing_core::scan::is_cloud_placeholder(&md)
                );
            }
            Err(e) => {
                let _ = writeln!(out, "métadonnées illisibles : {e}");
            }
        }
        if let Err(e) = std::fs::File::open(path) {
            let _ = writeln!(out, "ouverture impossible : {e}");
        }
        let t = Instant::now();
        let extracted = crate::content::read(path);
        let _ = writeln!(out, "lecture : {} ms, {} caractères", t.elapsed().as_millis(), extracted.as_ref().map(|x| x.text.chars().count()).unwrap_or(0));
        let content: Vec<Keyword> = extracted.as_ref().map(|x| keywords(&x.text, 30)).unwrap_or_default();
        let _ = writeln!(out, "titre déclaré : {:?}", extracted.as_ref().and_then(|x| x.title.clone()));
        let _ = writeln!(out, "titre déduit : {:?}", extracted.as_ref().and_then(|x| landing_core::naming::title_from_text(&x.text)));
        let _ = writeln!(
            out,
            "mots-clés : {}",
            content.iter().take(15).map(|k| format!("{} {:.2}", k.word, k.weight)).collect::<Vec<_>>().join(", ")
        );
        let ctx = name_context(zone_info.best_host(), extracted.as_ref(), &content);
        let names = propose_names(&file_name, &ctx);
        let title = landing_core::naming::best_title(&file_name, &ctx);
        let years = extracted.as_ref().map(|x| landing_core::text::years_in_text(&x.text)).unwrap_or_default();
        let _ = writeln!(out, "noms : {names:?}");
        let _ = writeln!(out, "titre retenu : {title:?} ; années du texte : {years:?}");
        let _ = writeln!(out, "sensible : {:?}", sensitive::assess(&file_name, extracted.as_ref().map(|x| x.text.as_str())));
        let signals = FileSignals::new(&file_name, zone_info.best_host().as_deref())
            .with_sources(sources)
            .with_content(content)
            .with_title(title.as_deref())
            .with_text_years(years);
        let learned = self.learned.read().unwrap();
        let index = self.index.read().unwrap();
        let content_index = self.content_index.read().unwrap();
        let s = engine::suggest(&index, &learned, &content_index, &signals, now_ms() / 1000, 8);
        let _ = writeln!(out, "confiant : {} ; nouveau dossier : {:?}", s.confident, s.new_folder.map(|n| n.name));
        let _ = writeln!(out, "index : {} dossiers ; contenu décrit : {} dossiers", index.folders.len(), content_index.len());
        for f in &s.folders {
            let parts: Vec<String> = f.parts.iter().filter(|(_, v)| v.abs() > 0.005).map(|(k, v)| format!("{k}={v:.2}")).collect();
            let _ = writeln!(out, "  {:.2} (indices {:.2}) {} | {} | {:?}", f.score, f.evidence, trail_of(&index, &f.path, true), parts.join(" "), f.reasons);
        }
        out
    }
}

/// Racine de mot → mot tel qu'écrit dans le nom du fichier (pour expliquer une
/// suggestion avec les mots de l'utilisateur, pas avec des racines tronquées).
pub fn original_words(stem: &str) -> HashMap<String, String> {
    use landing_core::text::{fold, split_words, stem as stem_of};
    let mut m = HashMap::new();
    for w in split_words(stem) {
        m.entry(stem_of(&fold(&w))).or_insert(w);
    }
    m
}

fn folder_choice(index: &FolderIndex, path: &Path, reasons: &[Reason], words: &HashMap<String, String>) -> FolderChoice {
    FolderChoice {
        path: path.to_string_lossy().into_owned(),
        label: folder_label(index, path),
        trail: trail_of(index, path, false),
        reasons: reasons
            .iter()
            .map(|r| match r {
                Reason::SameSource { host, count, same_page } => ReasonView {
                    id: if *same_page { "same_page" } else { "same_source" }.to_string(),
                    detail: Some(host.clone()),
                    count: Some(*count),
                },
                Reason::SimilarName(stems) => ReasonView {
                    id: r.id().to_string(),
                    detail: Some(stems.iter().map(|s| words.get(s).cloned().unwrap_or_else(|| s.clone())).collect::<Vec<_>>().join(", ")),
                    count: None,
                },
                Reason::SimilarFile(name) => ReasonView { id: r.id().to_string(), detail: Some(name.clone()), count: None },
                Reason::ContentMatch(w) | Reason::SimilarContent(w) => ReasonView { id: r.id().to_string(), detail: Some(w.join(", ")), count: None },
                _ => ReasonView { id: r.id().to_string(), detail: None, count: None },
            })
            .collect(),
    }
}
