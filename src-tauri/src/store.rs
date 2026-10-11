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
use landing_core::rules::{Observation, Rule, Trigger};
use landing_core::naming::split_name;
use landing_core::text::stems;
use landing_core::zone::source_keys_for_host;

/// Écriture atomique : on ne laisse jamais un fichier de données à moitié écrit.
/// Le fichier temporaire porte un nom unique : deux écritures simultanées du même
/// fichier (deux fils qui enregistrent la file) ne se marchent jamais dessus.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("tmp-{}-{n}", std::process::id()));
    let result = (|| {
        {
            let mut f = fs::File::create(&tmp)?;
            f.write_all(bytes)?;
            f.sync_all()?;
        }
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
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
    /// Langue de l'interface : `auto` (celle de Windows), `fr` ou `en`.
    pub language: String,
    /// Lire le texte des images et des PDF scannés (reconnaissance de Windows, locale).
    pub ocr: bool,
    /// Le démarrage automatique a déjà été réglé (au premier lancement, puis par l'utilisateur).
    pub autostart_decided: bool,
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
            language: "auto".into(),
            ocr: true,
            autostart_decided: false,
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
    /// Rang de la proposition choisie : 0, 1, 2 ; -1 = Parcourir ; -2 = nouveau dossier ;
    /// -3 = corbeille ; -4 = règle automatique.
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
    /// Règle automatique qui a rangé ce fichier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
}

/// Choix enregistré pour un rangement fait par une règle automatique.
pub const CHOICE_RULE: i32 = -4;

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

    /// Rangements actifs vus par les règles automatiques (du plus ancien au plus récent).
    pub fn rule_observations(&self) -> Vec<Observation> {
        self.entries
            .iter()
            .filter(|e| e.undone_at.is_none() && e.action != Action::Trash)
            .filter_map(|e| {
                let folder = PathBuf::from(e.to.as_ref()?).parent()?.to_path_buf();
                let (stem, ext) = split_name(&e.original_name());
                let sources = if e.sources.is_empty() { e.host.as_deref().map(source_keys_for_host).unwrap_or_default() } else { e.sources.clone() };
                Some(Observation { folder, sources, name_stems: stems(&stem), ext: ext.to_lowercase() })
            })
            .collect()
    }

    /// Chiffres de l'historique sur une période : de quoi mesurer la qualité des propositions.
    pub fn stats(&self, since_ms: u64) -> Stats {
        let mut st = Stats::default();
        for e in self.entries.iter().filter(|e| e.ts >= since_ms) {
            match e.action {
                Action::Trash => st.trashed += 1,
                _ if e.undone_at.is_some() => st.undone += 1,
                _ if e.choice == CHOICE_RULE => st.automatic += 1,
                _ => {
                    st.filed += 1;
                    match e.choice {
                        0 => st.first += 1,
                        1 | 2 => st.other_suggestion += 1,
                        -2 => st.new_folder += 1,
                        _ => st.browsed += 1,
                    }
                    if e.first_name {
                        st.first_name += 1;
                    }
                }
            }
        }
        st
    }
}

/// Chiffres de l'historique (fenêtre principale, et critère de succès de la V1 :
/// 70 % des fichiers rangés sur la première proposition).
#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    /// Rangés à la main (hors annulés et règles).
    pub filed: u32,
    /// … dont sur la première proposition.
    pub first: u32,
    /// … dont sur la 2e ou 3e proposition.
    pub other_suggestion: u32,
    /// … dont dans un nouveau dossier proposé.
    pub new_folder: u32,
    /// … dont via « Parcourir ».
    pub browsed: u32,
    /// … dont avec le premier nom proposé.
    pub first_name: u32,
    /// Rangés par une règle automatique.
    pub automatic: u32,
    pub trashed: u32,
    pub undone: u32,
}

// ---------------------------------------------------------------------------
// Règles automatiques
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleRecord {
    pub id: String,
    /// Clé du déclencheur (`src:host:…`, `word:racine.ext`), voir `landing_core::rules`.
    pub trigger: String,
    /// Description lisible : le site, ou le mot tel qu'écrit par l'utilisateur.
    pub label: String,
    pub folder: String,
    pub enabled: bool,
    pub created: u64,
    #[serde(default)]
    pub applied: u32,
    #[serde(default)]
    pub last_applied: Option<u64>,
}

impl RuleRecord {
    pub fn to_rule(&self) -> Option<Rule> {
        Some(Rule { id: self.id.clone(), trigger: Trigger::from_key(&self.trigger)?, folder: PathBuf::from(&self.folder), enabled: self.enabled })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RulesFile {
    pub rules: Vec<RuleRecord>,
    /// Propositions refusées : on ne les refait pas.
    pub declined: Vec<String>,
}

impl RulesFile {
    pub fn load(path: &Path) -> RulesFile {
        fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) {
        if let Ok(bytes) = serde_json::to_vec_pretty(self) {
            if let Err(e) = write_atomic(path, &bytes) {
                crate::warn!("règles non enregistrées : {e}");
            }
        }
    }

    pub fn active(&self) -> Vec<Rule> {
        self.rules.iter().filter_map(|r| r.to_rule()).collect()
    }

    /// Clés déjà réglées : règles existantes (actives ou non) et refus.
    pub fn known_keys(&self) -> Vec<String> {
        self.rules.iter().map(|r| r.trigger.clone()).chain(self.declined.iter().cloned()).collect()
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
