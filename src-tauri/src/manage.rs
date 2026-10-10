//! Commandes de la fenêtre principale : chiffres, règles automatiques, réglages.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_dialog::DialogExt;

use landing_core::fsops;
use landing_core::rules::Trigger;

use crate::state::{now_ms, rule_kind, trail_of, AppCore, Core};
use crate::store::{RuleRecord, Stats};

type CmdResult<T> = Result<T, String>;

fn fr() -> bool {
    crate::lang() == "fr"
}

// ---------------------------------------------------------------------------
// Chiffres
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsView {
    pub days: u32,
    pub recent: Stats,
    pub all_time: Stats,
}

/// Qualité des propositions : part des fichiers rangés sur la première (objectif V1 : 70 %).
#[tauri::command]
pub fn get_stats(core: State<'_, Core>, days: Option<u32>) -> StatsView {
    let days = days.unwrap_or(30).clamp(1, 3650);
    let since = now_ms().saturating_sub(days as u64 * 86_400_000);
    let h = core.history.lock().unwrap();
    StatsView { days, recent: h.stats(since), all_time: h.stats(0) }
}

// ---------------------------------------------------------------------------
// Grand ménage de Téléchargements
// ---------------------------------------------------------------------------

/// Fichiers rangés par lot lors d'un ménage (les plus récents d'abord).
const TIDY_BATCH: usize = 150;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DownloadsStatus {
    /// Fichiers qui traînent dans Téléchargements, pas encore dans la file.
    pub waiting: usize,
    /// Fichiers déjà dans la file « à ranger ».
    pub queued: usize,
    pub tidying: bool,
}

#[tauri::command]
pub fn downloads_status(core: State<'_, Core>) -> DownloadsStatus {
    DownloadsStatus {
        waiting: core.waiting_downloads().len(),
        queued: core.queue.lock().unwrap().len(),
        tidying: core.tidying.load(std::sync::atomic::Ordering::SeqCst),
    }
}

/// Ouvre la fenêtre de rangement sur toute la file (fichiers mis de côté compris).
#[tauri::command]
pub fn show_queue(app: AppHandle) {
    crate::commands::open_queue(&app);
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct TidyProgress {
    done: usize,
    total: usize,
}

/// Analyse les fichiers qui traînent dans Téléchargements, puis ouvre la fenêtre de
/// rangement sur toute la file. Rien n'est déplacé sans un clic.
#[tauri::command]
pub fn tidy_downloads(app: AppHandle, core: State<'_, Core>) -> usize {
    use std::sync::atomic::Ordering;
    let core: Core = core.inner().clone();
    if core.tidying.swap(true, Ordering::SeqCst) {
        return 0;
    }
    let files: Vec<PathBuf> = core.waiting_downloads().into_iter().take(TIDY_BATCH).collect();
    let total = files.len();
    crate::info!("grand ménage : {total} fichiers à analyser");
    std::thread::spawn(move || {
        for (i, p) in files.iter().enumerate() {
            // Mis de côté : pas de fenêtre pour chacun, on ouvre la file à la fin.
            core.analyze_and_enqueue(p, "update", true);
            let _ = app.emit("tidy-progress", TidyProgress { done: i + 1, total });
        }
        core.tidying.store(false, Ordering::SeqCst);
        let _ = app.emit("tidy-progress", TidyProgress { done: total, total });
        crate::commands::open_queue(&app);
    });
    total
}

// ---------------------------------------------------------------------------
// Règles automatiques
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleView {
    pub id: String,
    /// `page`, `source` ou `word`.
    pub kind: String,
    pub label: String,
    pub ext: Option<String>,
    pub folder: String,
    pub folder_label: String,
    pub trail: String,
    pub enabled: bool,
    pub applied: u32,
    pub last_applied: Option<u64>,
    pub created: u64,
    /// Le dossier de destination n'existe plus : la règle ne s'applique pas.
    pub missing: bool,
}

fn rule_view(core: &AppCore, r: &RuleRecord) -> RuleView {
    let folder = PathBuf::from(&r.folder);
    let (folder_label, trail) = {
        let index = core.index.read().unwrap();
        (crate::state::folder_label(&index, &folder), trail_of(&index, &folder, false))
    };
    let ext = match Trigger::from_key(&r.trigger) {
        Some(Trigger::NameWord { ext, .. }) => Some(ext),
        _ => None,
    };
    RuleView {
        id: r.id.clone(),
        kind: rule_kind(&r.trigger).to_string(),
        label: r.label.clone(),
        ext,
        folder_label,
        trail,
        folder: r.folder.clone(),
        enabled: r.enabled,
        applied: r.applied,
        last_applied: r.last_applied,
        created: r.created,
        missing: !folder.is_dir(),
    }
}

fn rules_changed(core: &AppCore) {
    core.rules.lock().unwrap().save(&core.rules_path());
    let _ = core.app.emit("rules-changed", ());
}

#[tauri::command]
pub fn get_rules(core: State<'_, Core>) -> Vec<RuleView> {
    let records: Vec<RuleRecord> = core.rules.lock().unwrap().rules.clone();
    let mut views: Vec<RuleView> = records.iter().map(|r| rule_view(&core, r)).collect();
    views.sort_by(|a, b| b.created.cmp(&a.created));
    views
}

/// L'utilisateur accepte la règle proposée après son 3e rangement identique.
#[tauri::command]
pub fn accept_rule(core: State<'_, Core>, key: String) -> CmdResult<RuleView> {
    let p = core.proposals.lock().unwrap().remove(&key).ok_or_else(|| "proposition expirée".to_string())?;
    let record = RuleRecord {
        id: format!("r{}", now_ms()),
        trigger: p.key.clone(),
        label: p.label.clone(),
        folder: p.folder.clone(),
        enabled: true,
        created: now_ms(),
        applied: 0,
        last_applied: None,
    };
    {
        let mut file = core.rules.lock().unwrap();
        file.rules.retain(|r| r.trigger != record.trigger);
        file.declined.retain(|d| d != &record.trigger);
        file.rules.push(record.clone());
    }
    crate::info!("règle acceptée : {} → {}", record.trigger, record.folder);
    rules_changed(&core);
    Ok(rule_view(&core, &record))
}

/// L'utilisateur refuse : on ne lui reproposera pas cette règle.
#[tauri::command]
pub fn decline_rule(core: State<'_, Core>, key: String) {
    core.proposals.lock().unwrap().remove(&key);
    {
        let mut file = core.rules.lock().unwrap();
        if !file.declined.contains(&key) {
            file.declined.push(key.clone());
        }
    }
    crate::info!("règle refusée : {key}");
    rules_changed(&core);
}

#[tauri::command]
pub fn set_rule_enabled(core: State<'_, Core>, id: String, enabled: bool) -> CmdResult<()> {
    {
        let mut file = core.rules.lock().unwrap();
        let r = file.rules.iter_mut().find(|r| r.id == id).ok_or_else(|| "règle introuvable".to_string())?;
        r.enabled = enabled;
    }
    rules_changed(&core);
    Ok(())
}

/// Supprime une règle (elle ne sera plus proposée).
#[tauri::command]
pub fn delete_rule(core: State<'_, Core>, id: String) -> CmdResult<()> {
    {
        let mut file = core.rules.lock().unwrap();
        let pos = file.rules.iter().position(|r| r.id == id).ok_or_else(|| "règle introuvable".to_string())?;
        let removed = file.rules.remove(pos);
        if !file.declined.contains(&removed.trigger) {
            file.declined.push(removed.trigger);
        }
    }
    rules_changed(&core);
    Ok(())
}

// ---------------------------------------------------------------------------
// Réglages
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RootView {
    pub path: String,
    pub label: String,
    /// `documents`, `desktop`, `pictures`, `videos`, `music`, `cloud`, `custom`.
    pub role: String,
    /// Ajouté par l'utilisateur (peut être retiré).
    pub custom: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    pub paused: bool,
    pub autostart: bool,
    pub timeout_secs: u32,
    pub read_folder_contents: bool,
    pub ocr: bool,
    /// Réglage : `auto`, `fr` ou `en`.
    pub language: String,
    /// Langue effective.
    pub lang: String,
    pub downloads: String,
    pub roots: Vec<RootView>,
    pub folders_indexed: usize,
    pub folders_described: usize,
    pub version: String,
}

fn settings_view(app: &AppHandle, core: &AppCore) -> SettingsView {
    let s = core.settings.lock().unwrap().clone();
    let (downloads, roots) = {
        let p = core.paths.read().unwrap();
        (p.downloads.to_string_lossy().into_owned(), p.roots.clone())
    };
    let roots = roots
        .iter()
        .map(|r| RootView {
            path: r.path.to_string_lossy().into_owned(),
            label: crate::state::root_label(r),
            role: format!("{:?}", r.role).to_lowercase(),
            custom: s.extra_roots.iter().any(|x| fsops::same_path(&PathBuf::from(x), &r.path)),
        })
        .collect();
    SettingsView {
        paused: s.paused,
        autostart: app.autolaunch().is_enabled().unwrap_or(false),
        timeout_secs: s.popup_timeout_secs,
        read_folder_contents: s.read_folder_contents,
        ocr: s.ocr,
        language: s.language.clone(),
        lang: crate::lang(),
        downloads,
        roots,
        folders_indexed: core.index.read().unwrap().folders.len(),
        folders_described: core.content_index.read().unwrap().len(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    }
}

#[tauri::command]
pub fn get_settings(app: AppHandle, core: State<'_, Core>) -> SettingsView {
    settings_view(&app, &core)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsPatch {
    pub paused: Option<bool>,
    pub autostart: Option<bool>,
    pub timeout_secs: Option<u32>,
    pub read_folder_contents: Option<bool>,
    pub ocr: Option<bool>,
    pub language: Option<String>,
}

#[tauri::command]
pub fn update_settings(app: AppHandle, core: State<'_, Core>, patch: SettingsPatch) -> CmdResult<SettingsView> {
    let language = {
        let mut s = core.settings.lock().unwrap();
        if let Some(v) = patch.paused {
            s.paused = v;
        }
        if let Some(v) = patch.timeout_secs {
            s.popup_timeout_secs = v.clamp(10, 300);
        }
        if let Some(v) = patch.read_folder_contents {
            s.read_folder_contents = v;
        }
        if let Some(v) = patch.ocr {
            s.ocr = v;
        }
        if let Some(v) = patch.language.as_deref() {
            s.language = if matches!(v, "fr" | "en") { v.to_string() } else { "auto".to_string() };
        }
        if patch.autostart.is_some() {
            s.autostart_decided = true;
        }
        s.save(&core.settings_path());
        s.language.clone()
    };
    if let Some(v) = patch.read_folder_contents {
        // Désactivé : on oublie tout de suite ce qu'on savait du contenu des dossiers.
        // Réactivé : on recharge les signatures connues sans attendre la prochaine passe.
        if v {
            crate::deep::reload_signatures(core.inner().clone());
        } else {
            *core.content_index.write().unwrap() = Default::default();
        }
    }
    if let Some(on) = patch.autostart {
        let al = app.autolaunch();
        let r = if on { al.enable() } else { al.disable() };
        if let Err(e) = r {
            crate::warn!("démarrage automatique : {e}");
            return Err(if fr() { "Windows a refusé de changer le démarrage automatique." } else { "Windows refused to change the startup setting." }.into());
        }
    }
    crate::set_lang(&language);
    crate::ocr::set_enabled(core.settings.lock().unwrap().ocr);
    crate::info!("réglages : {patch:?}");
    core.queue_changed("update"); // icône et menu (pause, démarrage, langue)
    let _ = app.emit("settings-changed", ());
    Ok(settings_view(&app, &core))
}

/// Ajoute un dossier où Landing peut ranger (un disque externe, un dossier de projets…).
#[tauri::command]
pub async fn add_root(app: AppHandle, core: State<'_, Core>) -> CmdResult<SettingsView> {
    let core: Core = core.inner().clone();
    let title = if fr() { "Ajouter un dossier où ranger" } else { "Add a folder to file into" };
    let app2 = app.clone();
    let picked: Option<PathBuf> = tauri::async_runtime::spawn_blocking(move || {
        app2.dialog().file().set_title(title).blocking_pick_folder().and_then(|fp| fp.into_path().ok())
    })
    .await
    .map_err(|e| e.to_string())?;
    let Some(path) = picked else { return Ok(settings_view(&app, &core)) };

    let (downloads, data_dir, roots) = {
        let p = core.paths.read().unwrap();
        (p.downloads.clone(), p.data_dir.clone(), p.roots.clone())
    };
    if fsops::is_inside(&path, &downloads) || fsops::is_inside(&path, &data_dir) {
        return Err(if fr() { "Ce dossier ne peut pas servir de rangement." } else { "This folder can't be used for filing." }.into());
    }
    if let Some(r) = roots.iter().find(|r| fsops::is_inside(&path, &r.path)) {
        let name = r.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        return Err(if fr() { format!("Ce dossier fait déjà partie de « {name} ».") } else { format!("This folder is already part of “{name}”.") });
    }
    if let Some(r) = roots.iter().find(|r| fsops::is_inside(&r.path, &path)) {
        let name = r.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        return Err(if fr() {
            format!("Ce dossier contient déjà « {name} » : choisis un dossier plus précis.")
        } else {
            format!("This folder already contains “{name}”: pick a more specific one.")
        });
    }
    {
        let mut s = core.settings.lock().unwrap();
        s.extra_roots.push(path.to_string_lossy().into_owned());
        s.save(&core.settings_path());
    }
    crate::info!("racine ajoutée : {}", path.display());
    core.reload_roots();
    let _ = app.emit("settings-changed", ());
    Ok(settings_view(&app, &core))
}

#[tauri::command]
pub fn remove_root(app: AppHandle, core: State<'_, Core>, path: String) -> SettingsView {
    {
        let mut s = core.settings.lock().unwrap();
        s.extra_roots.retain(|r| !fsops::same_path(&PathBuf::from(r), &PathBuf::from(&path)));
        s.save(&core.settings_path());
    }
    crate::info!("racine retirée : {path}");
    core.reload_roots();
    let _ = app.emit("settings-changed", ());
    settings_view(&app, &core)
}
