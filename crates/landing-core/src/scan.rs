//! Indexation des dossiers de l'utilisateur.
//!
//! Le moteur ne propose que des dossiers qui existent déjà chez l'utilisateur
//! (décision produit : pas d'arborescence imposée). Pour chacun, on retient :
//! les mots de son nom, ceux de ses dossiers parents, les mots des noms de fichiers
//! qu'il contient (sa « signature »), la répartition des extensions et l'activité récente.
//!
//! Rien n'est lu dans les fichiers eux-mêmes, et l'arborescence ne quitte jamais le PC.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::download::is_ignored_name;
use crate::naming::split_name;
use crate::text::{fold, stems};

/// Rôle d'un dossier racine, pour les propositions par défaut (images → Images…).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RootRole {
    Documents,
    Desktop,
    Pictures,
    Videos,
    Music,
    /// OneDrive, Dropbox, Google Drive…
    Cloud,
    /// Dossier ajouté par l'utilisateur.
    Custom,
}

#[derive(Debug, Clone)]
pub struct Root {
    pub path: PathBuf,
    pub role: RootRole,
}

/// Réglages de l'indexation.
#[derive(Debug, Clone)]
pub struct ScanOptions {
    pub max_depth: usize,
    pub max_folders: usize,
    /// Noms de fichiers retenus par dossier pour sa signature (les plus récents).
    pub max_names_per_folder: usize,
    /// Fichiers retenus pour la détection de doublons.
    pub max_size_entries: usize,
    /// Dossiers à ne jamais proposer ni parcourir (Téléchargements, données de l'app…).
    pub excluded: Vec<PathBuf>,
}

impl Default for ScanOptions {
    fn default() -> Self {
        ScanOptions {
            max_depth: 6,
            max_folders: 10_000,
            max_names_per_folder: 80,
            max_size_entries: 200_000,
            excluded: Vec::new(),
        }
    }
}

/// Un dossier candidat.
#[derive(Debug, Clone)]
pub struct FolderInfo {
    pub path: PathBuf,
    /// Index de la racine dans [`FolderIndex::roots`].
    pub root: usize,
    pub depth: u16,
    /// Racines des mots du nom du dossier.
    pub name_stems: Vec<String>,
    /// Racines des mots des dossiers parents (hors nom de la racine).
    pub ancestor_stems: Vec<String>,
    /// Racine de mot → nombre de fichiers du dossier dont le nom la contient.
    pub content: HashMap<String, u32>,
    /// Extension (minuscules) → nombre de fichiers.
    pub ext_counts: HashMap<String, u32>,
    /// Noms des fichiers les plus récents (pour expliquer une suggestion : « Déjà ici : TD2 micro.pdf »).
    pub recent_names: Vec<String>,
    pub file_count: u32,
    /// Dernière activité observée (secondes Unix).
    pub modified_secs: u64,
    /// Projet de code (`.git`, `package.json`…) : proposé, mais jamais parcouru.
    pub is_code_project: bool,
    /// Dossier fabriqué par un programme (nommé par une date, un identifiant, ou
    /// `Page_files` d'une page web enregistrée), ou situé dans un tel dossier.
    pub is_generated: bool,
}

/// Nom de dossier fabriqué par un programme : date seule (`2026-10-10`, `20261010`),
/// identifiant (`9f8a7b6c-…`, hash), ou fichiers d'une page web enregistrée (`Page_files`).
pub fn is_machine_dir_name(name: &str) -> bool {
    let n = name.trim();
    let digits: String = n.chars().filter(|c| c.is_ascii_digit()).collect();
    let only_date_chars = n.chars().all(|c| c.is_ascii_digit() || matches!(c, '-' | '_' | '.' | 'T' | ' ' | ':'));
    if only_date_chars && (8..=14).contains(&digits.len()) {
        if let Ok(y) = digits[..4].parse::<u32>() {
            if (1990..=2099).contains(&y) {
                return true;
            }
        }
    }
    let low = n.to_lowercase();
    if low.ends_with("_files") || low.ends_with("_fichiers") || low.ends_with("-files") {
        return true;
    }
    crate::text::is_noise_chunk(n) || {
        // UUID : 8-4-4-4-12 caractères hexadécimaux.
        let parts: Vec<&str> = n.split('-').collect();
        parts.len() == 5 && parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12]) && n.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
    }
}

/// Index de tous les dossiers candidats.
#[derive(Debug, Clone, Default)]
pub struct FolderIndex {
    pub roots: Vec<Root>,
    pub folders: Vec<FolderInfo>,
    /// Taille → fichiers de cette taille (détection de doublons sans tout relire).
    pub sizes: HashMap<u64, Vec<PathBuf>>,
    /// Poids IDF de chaque racine de mot (rare = discriminant).
    pub idf: HashMap<String, f32>,
    by_path: HashMap<String, usize>,
}

/// Noms de fichiers récents gardés par dossier.
const MAX_RECENT_NAMES: usize = 40;

/// Noms de dossiers jamais parcourus (comparés sans accents ni casse).
const SKIP_DIRS: &[&str] = &[
    "node_modules", ".git", ".svn", ".hg", "__pycache__", ".venv", "venv", ".idea", ".vscode",
    "appdata", "application data", "$recycle.bin", "system volume information", "windowspowershell",
    "powershell", "my games", "custom office templates", "modeles office personnalises",
    "fichiers outlook", "outlook files", "iisexpress", "my web sites", "sql server management studio",
    "visual studio 2019", "visual studio 2022", "visual studio code", ".cache", ".tmp", "cache",
    "temp", "tmp", "$windows.~bt", "onenote notebooks", "my music", "my pictures", "my videos",
    "ma musique", "mes images", "mes videos",
];

/// Fichiers qui signalent un projet de code.
const CODE_MARKERS: &[&str] = &[
    ".git", "package.json", "cargo.toml", "pyproject.toml", "requirements.txt", "go.mod", "pom.xml",
    "build.gradle", "composer.json", "gemfile", "makefile", "cmakelists.txt", ".sln",
];

/// Noms de racines trop génériques pour servir d'indice.
const GENERIC_ROOT_STEMS: &[&str] = &[
    "document", "documents", "desktop", "bureau", "picture", "image", "photo", "video", "music",
    "musique", "onedrive", "dropbox", "google", "drive", "icloud", "personnel", "personal", "user",
];

pub fn is_generic_root_stem(s: &str) -> bool {
    GENERIC_ROOT_STEMS.iter().any(|w| crate::text::stem(w) == s)
}

/// Noms de conteneurs (« Documents », « Bureau », « OneDrive »…), sans les noms de
/// types (« Photos », « Vidéos ») qui, eux, sont de vraies destinations.
const CONTAINER_STEMS: &[&str] = &[
    "document", "documents", "desktop", "bureau", "onedrive", "dropbox", "google", "drive", "icloud", "personnel",
    "personal", "user", "mes", "my",
];

/// Dossier dont le nom est celui d'un conteneur (« Documents » dans OneDrive) : trop vague.
pub fn is_container_name(stems: &[String]) -> bool {
    !stems.is_empty() && stems.iter().all(|s| CONTAINER_STEMS.iter().any(|w| crate::text::stem(w) == *s))
}

/// Clé de comparaison d'un chemin (insensible à la casse sous Windows).
pub fn path_key(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let s = s.trim_end_matches('/').to_string();
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s
    }
}

fn secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

#[cfg(windows)]
fn attributes(md: &fs::Metadata) -> u32 {
    use std::os::windows::fs::MetadataExt;
    md.file_attributes()
}

#[cfg(not(windows))]
fn attributes(_md: &fs::Metadata) -> u32 {
    0
}

const ATTR_HIDDEN: u32 = 0x2;
const ATTR_SYSTEM: u32 = 0x4;
const ATTR_OFFLINE: u32 = 0x1000;
const ATTR_RECALL_ON_DATA_ACCESS: u32 = 0x400000;

/// Fichier présent uniquement dans le cloud (OneDrive « à la demande ») : le lire le téléchargerait.
///
/// Attention : on ne teste pas `RECALL_ON_OPEN` (0x40000), qui a la même valeur que
/// `FILE_ATTRIBUTE_EA` (attributs étendus), présent sur des fichiers tout à fait locaux.
pub fn is_cloud_placeholder(md: &fs::Metadata) -> bool {
    attributes(md) & (ATTR_OFFLINE | ATTR_RECALL_ON_DATA_ACCESS) != 0
}

/// Attributs Windows bruts (diagnostic).
pub fn raw_attributes(md: &fs::Metadata) -> u32 {
    attributes(md)
}

/// Dossier qu'on ne montre ni n'indexe : caché, système, ou technique (`node_modules`…).
pub fn is_skipped_dir(name: &str, md: &fs::Metadata) -> bool {
    should_skip_dir(name, md)
}

fn should_skip_dir(name: &str, md: &fs::Metadata) -> bool {
    if name.starts_with('.') || name.starts_with('$') || name.starts_with('~') {
        return true;
    }
    let attrs = attributes(md);
    if attrs & (ATTR_HIDDEN | ATTR_SYSTEM) != 0 {
        return true;
    }
    let f = fold(name);
    SKIP_DIRS.contains(&f.as_str()) || f.starts_with("visual studio")
}

/// Parcourt les racines et construit l'index.
pub fn scan(roots: &[Root], opts: &ScanOptions) -> FolderIndex {
    let mut index = FolderIndex { roots: roots.to_vec(), ..Default::default() };
    let excluded: Vec<String> = opts.excluded.iter().map(|p| path_key(p)).collect();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut size_entries = 0usize;

    for (ri, root) in roots.iter().enumerate() {
        // pile : (chemin, profondeur, racines des ancêtres, dans un dossier fabriqué)
        let mut stack: Vec<(PathBuf, u16, Vec<String>, bool)> = vec![(root.path.clone(), 0, Vec::new(), false)];
        while let Some((dir, depth, ancestors, in_generated)) = stack.pop() {
            if index.folders.len() >= opts.max_folders {
                break;
            }
            let key = path_key(&dir);
            if !seen.insert(key.clone()) {
                continue; // racines imbriquées (Documents dans OneDrive) : une seule fois
            }
            if excluded.iter().any(|e| key == *e || key.starts_with(&format!("{e}/"))) {
                continue;
            }
            let Ok(entries) = fs::read_dir(&dir) else { continue };

            let mut files: Vec<(String, u64, u64, PathBuf, bool)> = Vec::new(); // nom, taille, mtime, chemin, placeholder
            let mut subdirs: Vec<PathBuf> = Vec::new();
            let mut is_code = false;
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let lname = name.to_lowercase();
                if CODE_MARKERS.contains(&lname.as_str()) || lname.ends_with(".sln") {
                    is_code = true;
                }
                let Ok(ft) = entry.file_type() else { continue };
                if ft.is_symlink() {
                    continue; // liens et jonctions : jamais suivis (boucles, doublons)
                }
                let Ok(md) = entry.metadata() else { continue };
                if ft.is_dir() {
                    if !should_skip_dir(&name, &md) {
                        subdirs.push(entry.path());
                    }
                } else if ft.is_file() && !is_ignored_name(&name) && attributes(&md) & ATTR_HIDDEN == 0 {
                    let mtime = md.modified().map(secs).unwrap_or(0);
                    files.push((name, md.len(), mtime, entry.path(), is_cloud_placeholder(&md)));
                }
            }

            // Signature : les fichiers les plus récents.
            files.sort_by(|a, b| b.2.cmp(&a.2));
            let mut content: HashMap<String, u32> = HashMap::new();
            let mut ext_counts: HashMap<String, u32> = HashMap::new();
            for (name, _, _, _, _) in files.iter().take(opts.max_names_per_folder) {
                let (stem, ext) = split_name(name);
                for s in stems(&stem) {
                    *content.entry(s).or_insert(0) += 1;
                }
                if !ext.is_empty() {
                    *ext_counts.entry(ext.to_lowercase()).or_insert(0) += 1;
                }
            }
            for (_, size, _, path, placeholder) in &files {
                if *size > 0 && !*placeholder && size_entries < opts.max_size_entries {
                    index.sizes.entry(*size).or_default().push(path.clone());
                    size_entries += 1;
                }
            }
            let dir_mtime = fs::metadata(&dir).and_then(|m| m.modified()).map(secs).unwrap_or(0);
            let newest_file = files.first().map(|f| f.2).unwrap_or(0);

            let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let name_stems = if depth == 0 {
                stems(&name).into_iter().filter(|s| !is_generic_root_stem(s)).collect()
            } else {
                stems(&name)
            };

            let recent_names: Vec<String> = files.iter().take(MAX_RECENT_NAMES).map(|f| f.0.clone()).collect();
            let is_generated = in_generated || (depth > 0 && is_machine_dir_name(&name));
            index.by_path.insert(key, index.folders.len());
            index.folders.push(FolderInfo {
                path: dir.clone(),
                root: ri,
                depth,
                name_stems: name_stems.clone(),
                ancestor_stems: ancestors.clone(),
                content,
                ext_counts,
                recent_names,
                file_count: files.len() as u32,
                modified_secs: dir_mtime.max(newest_file),
                is_code_project: is_code && depth > 0,
                is_generated,
            });

            if (is_code && depth > 0) || depth as usize >= opts.max_depth {
                continue;
            }
            let mut child_ancestors = ancestors;
            if depth > 0 {
                child_ancestors.extend(name_stems);
            }
            subdirs.sort();
            for sd in subdirs.into_iter().rev() {
                stack.push((sd, depth + 1, child_ancestors.clone(), is_generated));
            }
        }
    }
    index.recompute_idf();
    index
}

impl FolderIndex {
    /// Recalcule les poids IDF : une racine de mot présente dans peu de dossiers pèse lourd.
    pub fn recompute_idf(&mut self) {
        let n = self.folders.len().max(1) as f32;
        let mut df: HashMap<String, u32> = HashMap::new();
        for f in &self.folders {
            let mut seen: Vec<&String> = Vec::new();
            for s in f.name_stems.iter().chain(f.ancestor_stems.iter()).chain(f.content.keys()) {
                if !seen.contains(&s) {
                    seen.push(s);
                    *df.entry(s.clone()).or_insert(0) += 1;
                }
            }
        }
        self.idf = df.into_iter().map(|(s, d)| (s, ((n + 1.0) / (d as f32 + 0.5)).ln().max(0.1))).collect();
    }

    /// Poids d'une racine de mot (un mot jamais vu est très discriminant).
    pub fn idf_of(&self, stem: &str) -> f32 {
        self.idf.get(stem).copied().unwrap_or_else(|| ((self.folders.len() as f32 + 1.0) / 0.5).ln().max(0.1))
    }

    pub fn find(&self, path: &Path) -> Option<usize> {
        self.by_path.get(&path_key(path)).copied()
    }

    pub fn root_with_role(&self, role: RootRole) -> Option<&Root> {
        self.roots.iter().find(|r| r.role == role)
    }

    /// Fichiers déjà présents ayant exactement cette taille.
    pub fn same_size(&self, size: u64) -> &[PathBuf] {
        self.sizes.get(&size).map(|v| v.as_slice()).unwrap_or(&[])
    }

    /// Met à jour l'index après le rangement d'un fichier (sans tout reparcourir).
    pub fn record_file(&mut self, folder: &Path, file_name: &str, size: u64, now_secs: u64) {
        let idx = match self.find(folder) {
            Some(i) => i,
            None => {
                // Nouveau dossier : on le rattache à la racine qui le contient.
                let Some(root) = self.roots.iter().position(|r| crate::fsops::is_inside(folder, &r.path)) else {
                    return;
                };
                let rel_depth = folder
                    .strip_prefix(&self.roots[root].path)
                    .map(|r| r.components().count())
                    .unwrap_or(1) as u16;
                let ancestors: Vec<String> = folder
                    .strip_prefix(&self.roots[root].path)
                    .ok()
                    .and_then(|r| r.parent())
                    .map(|p| p.components().flat_map(|c| stems(&c.as_os_str().to_string_lossy())).collect())
                    .unwrap_or_default();
                let name = folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.by_path.insert(path_key(folder), self.folders.len());
                self.folders.push(FolderInfo {
                    path: folder.to_path_buf(),
                    root,
                    depth: rel_depth,
                    name_stems: stems(&name),
                    ancestor_stems: ancestors,
                    content: HashMap::new(),
                    ext_counts: HashMap::new(),
                    recent_names: Vec::new(),
                    file_count: 0,
                    modified_secs: now_secs,
                    is_code_project: false,
                    // Choisi par l'utilisateur : jamais considéré comme fabriqué.
                    is_generated: false,
                });
                self.folders.len() - 1
            }
        };
        let (stem, ext) = split_name(file_name);
        let f = &mut self.folders[idx];
        for s in stems(&stem) {
            *f.content.entry(s).or_insert(0) += 1;
        }
        if !ext.is_empty() {
            *f.ext_counts.entry(ext.to_lowercase()).or_insert(0) += 1;
        }
        f.file_count += 1;
        f.modified_secs = now_secs;
        f.recent_names.insert(0, file_name.to_string());
        f.recent_names.truncate(MAX_RECENT_NAMES);
        if size > 0 {
            self.sizes.entry(size).or_default().push(folder.join(file_name));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn scans_structure_and_skips_noise() {
        let t = TempDir::new("scan");
        t.file("Documents/HEC/Cours/Microéconomie/TD1 micro.pdf", b"a");
        t.file("Documents/HEC/Cours/Microéconomie/TD2 micro.pdf", b"bb");
        t.file("Documents/Factures/EDF/Facture EDF septembre.pdf", b"ccc");
        t.file("Documents/projet-web/package.json", b"{}");
        t.file("Documents/projet-web/src/index.js", b"x");
        t.file("Documents/node_modules/x/index.js", b"x");
        t.file("Documents/~$verrou.docx", b"x");
        t.file("Downloads/a.pdf", b"x");

        let roots = vec![Root { path: t.path().join("Documents"), role: RootRole::Documents }];
        let idx = scan(&roots, &ScanOptions { excluded: vec![t.path().join("Downloads")], ..Default::default() });

        let micro = idx.find(&t.path().join("Documents/HEC/Cours/Microéconomie")).expect("dossier indexé");
        let f = &idx.folders[micro];
        assert_eq!(f.name_stems, vec!["microeconomi"]);
        assert_eq!(f.ancestor_stems, vec!["hec", "cour"]);
        assert_eq!(f.content.get("micro"), Some(&2));
        assert_eq!(f.ext_counts.get("pdf"), Some(&2));

        let web = idx.find(&t.path().join("Documents/projet-web")).expect("projet de code proposé");
        assert!(idx.folders[web].is_code_project);
        assert!(idx.find(&t.path().join("Documents/projet-web/src")).is_none(), "projet de code non parcouru");
        assert!(idx.find(&t.path().join("Documents/node_modules")).is_none());
        assert_eq!(idx.same_size(3).len(), 1);
        // Racine : nom générique retiré.
        let root = idx.find(&t.path().join("Documents")).unwrap();
        assert!(idx.folders[root].name_stems.is_empty());
    }

    #[test]
    fn record_file_updates_and_creates() {
        let t = TempDir::new("record");
        t.dir("Documents/Factures");
        let roots = vec![Root { path: t.path().join("Documents"), role: RootRole::Documents }];
        let mut idx = scan(&roots, &ScanOptions::default());
        let newf = t.path().join("Documents/Factures/Orange");
        idx.record_file(&newf, "Facture Orange octobre.pdf", 1234, 99);
        let i = idx.find(&newf).unwrap();
        assert_eq!(idx.folders[i].ancestor_stems, vec!["factur"]);
        assert_eq!(idx.folders[i].content.get("orang"), Some(&1));
        assert_eq!(idx.same_size(1234).len(), 1);
    }
}
