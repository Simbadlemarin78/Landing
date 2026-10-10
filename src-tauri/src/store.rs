//! Persistance : réglages, historique des rangements, file « à ranger ».
//!
//! - `settings.json` : écrit de façon atomique (fichier temporaire puis renommage).
//! - `history.jsonl` : une ligne par événement, en ajout seulement ; une annulation
//!   ajoute une ligne `undo` plutôt que de réécrire le fichier. Une ligne illisible
//!   (coupure de courant) est ignorée sans perdre le reste.
//! - `queue.json` : fichiers mis de côté, retrouvés au redémarrage.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use landing_core::engine::LearnEvent;
use landing_core::naming::split_name;
use landing_core::text::stems;
use landing_core::zone::source_keys_for_host;

/// Écriture atomique : on ne laisse jamais un fichier de données à moitié écrit.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)
}

// ---------------------------------------------------------------------------
// Réglages
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub version: u32,
    /// Surveillance suspendue.
    pub paused: bool,
    /// Délai avant de mettre un fichier ignoré dans la file « à ranger ».
    pub popup_timeout_secs: u32,
    /// Racines ajoutées par l'utilisateur.
    pub extra_roots: Vec<String>,
    /// Bienvenue déjà affichée.
    pub welcomed: bool,
    /// Lire quelques documents de chaque dossier pour savoir de quoi il parle (local).
    pub read_folder_contents: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            version: 1,
            paused: false,
            popup_timeout_secs: 30,
            extra_roots: Vec::new(),
            welcomed: false,
            read_folder_contents: true,
        }
    }
}

impl Settings {
    pub fn load(path: &Path) -> Settings {
        fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) {
        if let Ok(bytes) = serde_json::to_vec_pretty(self) {
            if let Err(e) = write_atomic(path, &bytes) {
                crate::warn!("réglages non enregistrés : {e}");
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Historique
// ---------------------------------------------------------------------------

/// Durée pendant laquelle un rangement peut être annulé.
pub const UNDO_WINDOW_MS: u64 = 30 * 24 * 3600 * 1000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    /// Fichier déplacé (et éventuellement renommé).
    Move,
    /// Archive extraite dans un dossier, archive envoyée à la corbeille.
    Extract,
    /// Fichier envoyé à la corbeille (sur clic explicite).
    Trash,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: String,
    /// Horodatage en millisecondes.
    pub ts: u64,
    pub action: Action,
    /// Emplacement d'origine (dans Téléchargements).
    pub from: String,
    /// Nouvel emplacement (absent pour la corbeille).
    pub to: Option<String>,
    pub host: Option<String>,
    pub size: u64,
    /// Rang de la proposition choisie : 0, 1, 2 ; -1 = Parcourir ; -2 = nouveau dossier.
    pub choice: i32,
    /// Le nom choisi est-il celui proposé en premier ?
    #[serde(default)]
    pub first_name: bool,
    #[serde(default)]
    pub undone_at: Option<u64>,
    /// Clés de source (`page:…`, `host:…`, `domain:…`).
    #[serde(default)]
    pub sources: Vec<String>,
    /// Racines des principaux mots du contenu (vide pour un document sensible).
    #[serde(default)]
    pub keywords: Vec<String>,
}

impl HistoryEntry {
    pub fn original_name(&self) -> String {
        Path::new(&self.from).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }

    /// Événement d'apprentissage pour le moteur (seulement pour les rangements actifs).
    pub fn learn_event(&self) -> Option<LearnEvent> {
        if self.undone_at.is_some() || self.action == Action::Trash {
            return None;
        }
        // `to` est le fichier rangé, ou le dossier extrait : dans les deux cas, le
        // dossier choisi par l'utilisateur est son parent.
        let folder = PathBuf::from(self.to.as_ref()?).parent()?.to_path_buf();
        let (stem, ext) = split_name(&self.original_name());
        let sources = if self.sources.is_empty() {
            self.host.as_deref().map(source_keys_for_host).unwrap_or_default()
        } else {
            self.sources.clone()
        };
        Some(LearnEvent {
            folder,
            sources,
            ext: ext.to_lowercase(),
            stems: stems(&stem),
            content: self.keywords.clone(),
            ts_secs: self.ts / 1000,
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
enum Line {
    Entry(HistoryEntry),
    Undo { id: String, ts: u64 },
}

pub struct History {
    path: PathBuf,
    pub entries: Vec<HistoryEntry>,
}

impl History {
    pub fn load(path: &Path) -> History {
        let mut entries: Vec<HistoryEntry> = Vec::new();
        if let Ok(text) = fs::read_to_string(path) {
            for line in text.lines().filter(|l| !l.trim().is_empty()) {
                match serde_json::from_str::<Line>(line) {
                    Ok(Line::Entry(e)) => entries.push(e),
                    Ok(Line::Undo { id, ts }) => {
                        if let Some(e) = entries.iter_mut().find(|e| e.id == id) {
                            e.undone_at = Some(ts);
                        }
                    }
                    Err(e) => crate::warn!("ligne d'historique ignorée : {e}"),
                }
            }
        }
        History { path: path.to_path_buf(), entries }
    }

    fn append_line(&self, line: &Line) {
        let Ok(json) = serde_json::to_string(line) else { return };
        if let Some(parent) = self.path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        match OpenOptions::new().create(true).append(true).open(&self.path) {
            Ok(mut f) => {
                let _ = f.write_all(format!("{json}\n").as_bytes());
                let _ = f.sync_data();
            }
            Err(e) => crate::warn!("historique non enregistré : {e}"),
        }
    }

    pub fn add(&mut self, entry: HistoryEntry) {
        self.append_line(&Line::Entry(entry.clone()));
        self.entries.push(entry);
    }

    pub fn mark_undone(&mut self, id: &str, ts: u64) {
        self.append_line(&Line::Undo { id: id.to_string(), ts });
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
            e.undone_at = Some(ts);
        }
    }

    pub fn get(&self, id: &str) -> Option<&HistoryEntry> {
        self.entries.iter().find(|e| e.id == id)
    }

    pub fn learn_events(&self) -> Vec<LearnEvent> {
        self.entries.iter().filter_map(|e| e.learn_event()).collect()
    }
}

// ---------------------------------------------------------------------------
// File « à ranger »
// ---------------------------------------------------------------------------

pub fn load_queue(path: &Path) -> Vec<String> {
    fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save_queue(path: &Path, paths: &[String]) {
    if let Ok(bytes) = serde_json::to_vec_pretty(paths) {
        if let Err(e) = write_atomic(path, &bytes) {
            crate::warn!("file d'attente non enregistrée : {e}");
        }
    }
}
