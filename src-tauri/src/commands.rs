//! Commandes appelées par l'interface.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;

use landing_core::fsops::{self, is_locked, move_no_clobber, valid_folder_name};
use landing_core::naming::{sanitize_component, split_name};

use crate::state::{now_ms, AppCore, Core, ItemStatus, PendingItem};
use crate::store::{Action, HistoryEntry, UNDO_WINDOW_MS};
use crate::windows;

type CmdResult<T> = Result<T, String>;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bootstrap {
    pub lang: String,
    pub downloads: String,
    pub timeout_secs: u32,
    pub paused: bool,
    pub welcomed: bool,
}

#[tauri::command]
pub fn get_bootstrap(core: State<'_, Core>) -> Bootstrap {
    let s = core.settings.lock().unwrap();
    Bootstrap {
        lang: crate::lang(),
        downloads: core.downloads().to_string_lossy().into_owned(),
        timeout_secs: s.popup_timeout_secs,
        paused: s.paused,
        welcomed: s.welcomed,
    }
}

/// Erreurs et messages de l'interface, recopiés dans le journal de l'app.
#[tauri::command]
pub fn ui_log(level: String, message: String) {
    let msg: String = message.chars().take(2000).collect();
    if level == "error" {
        crate::warn!("[ui] {msg}");
    } else {
        crate::info!("[ui] {msg}");
    }
}

#[tauri::command]
pub fn mark_welcomed(core: State<'_, Core>) {
    let mut s = core.settings.lock().unwrap();
    s.welcomed = true;
    s.save(&core.settings_path());
}

/// `arrival` : fichiers récents non mis de côté ; `all` : toute la file.
#[tauri::command]
pub fn get_queue(core: State<'_, Core>, mode: String) -> Vec<PendingItem> {
    let q = core.queue.lock().unwrap();
    q.iter().filter(|i| mode == "all" || !i.deferred).cloned().collect()
}

#[tauri::command]
pub fn popup_show(app: AppHandle, height: f64, focus: bool) {
    windows::show_popup(&app, height, focus);
}

#[tauri::command]
pub fn popup_hide(app: AppHandle) {
    windows::hide_popup(&app);
}

/// Ouvre la fenêtre de rangement avec toute la file, et lui donne le clavier.
pub fn open_queue(app: &AppHandle) {
    let core = app.state::<Core>();
    let count = core.queue.lock().unwrap().len();
    let _ = app.emit("queue-changed", crate::state::QueueChanged { reason: "open".into(), count });
}

#[tauri::command]
pub fn open_history(app: AppHandle) {
    windows::open_history(&app, crate::tray::texts(&crate::lang()).history_title);
}

#[tauri::command]
pub fn defer_items(core: State<'_, Core>, ids: Vec<String>) {
    {
        let mut q = core.queue.lock().unwrap();
        for i in q.iter_mut().filter(|i| ids.contains(&i.id)) {
            i.deferred = true;
        }
    }
    core.queue_changed("update");
}

/// Laisse le fichier dans Téléchargements et ne le repropose plus.
#[tauri::command]
pub fn dismiss_item(core: State<'_, Core>, id: String) {
    if let Some(item) = core.remove_item(&id) {
        core.dismissed.lock().unwrap().insert(landing_core::scan::path_key(Path::new(&item.path)));
        core.queue_changed("update");
    }
}

#[tauri::command]
pub fn open_item(core: State<'_, Core>, id: String) -> CmdResult<()> {
    let item = core.item(&id).ok_or_else(|| "fichier introuvable".to_string())?;
    crate::platform::open_path(Path::new(&item.path))
}

#[tauri::command]
pub async fn pick_folder(app: AppHandle) -> Option<String> {
    let title = if crate::lang() == "fr" { "Choisir le dossier de destination" } else { "Choose the destination folder" };
    let start = app.state::<Core>().paths.read().unwrap().roots.first().map(|r| r.path.clone());
    tauri::async_runtime::spawn_blocking(move || {
        let mut dlg = app.dialog().file().set_title(title);
        if let Some(dir) = start {
            dlg = dlg.set_directory(dir);
        }
        dlg.blocking_pick_folder().and_then(|fp| fp.into_path().ok()).map(|p| p.to_string_lossy().into_owned())
    })
    .await
    .ok()
    .flatten()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitResult {
    /// `done` : rangé ; `waiting` : fichier verrouillé, nouvel essai automatique.
    pub status: String,
    pub path: Option<String>,
    /// Entrée d'historique, pour proposer « Annuler » juste après.
    pub entry_id: Option<String>,
}

fn target_folder(folder: &str, create: bool) -> CmdResult<PathBuf> {
    let p = PathBuf::from(folder);
    if create {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if !valid_folder_name(&name) {
            return Err("nom de dossier invalide".into());
        }
        let parent = p.parent().ok_or_else(|| "dossier parent introuvable".to_string())?;
        if !parent.is_dir() {
            return Err("le dossier parent n'existe plus".into());
        }
    } else if !p.is_dir() {
        return Err("ce dossier n'existe plus".into());
    }
    Ok(p)
}

/// Enregistre un rangement réussi : historique, apprentissage, index, interface.
fn record_success(core: &Arc<AppCore>, item: &PendingItem, final_path: &Path, action: Action, choice: i32, name: &str) -> String {
    core.remove_item(&item.id);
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
    };
    let event = entry.learn_event();
    // Le contenu de ce fichier enrichit la description du dossier choisi.
    if let Some(folder) = final_path.parent() {
        core.content_index.write().unwrap().blend(folder, &item.keywords, 0.25);
    }
    core.history.lock().unwrap().add(entry);
    if let Some(ev) = event {
        core.learned.write().unwrap().add(&ev);
    }
    if let (Some(folder), Some(fname)) = (final_path.parent(), final_path.file_name()) {
        core.index.write().unwrap().record_file(folder, &fname.to_string_lossy(), item.size, now_ms() / 1000);
    }
    crate::info!("rangé : {} → {}", item.file_name, final_path.display());
    core.queue_changed("update");
    let _ = core.app.emit("history-changed", ());
    entry_id
}

/// Déplace avec nouvel essai automatique tant que le fichier est verrouillé (ouvert
/// dans une autre application), jusqu'à 2 minutes.
fn spawn_retry(core: Arc<AppCore>, item: PendingItem, folder: PathBuf, stem: String, choice: i32, open_after: bool) {
    std::thread::spawn(move || {
        for _ in 0..120 {
            std::thread::sleep(Duration::from_secs(1));
            if core.item(&item.id).is_none() {
                return; // annulé ou traité entre-temps
            }
            match move_no_clobber(Path::new(&item.path), &folder, &stem, &item.ext) {
                Ok(final_path) => {
                    let _ = record_success(&core, &item, &final_path, Action::Move, choice, &stem);
                    if open_after {
                        let _ = crate::platform::open_path(&final_path);
                    }
                    return;
                }
                Err(e) if is_locked(&e) => continue,
                Err(e) => {
                    crate::warn!("échec du rangement de {} : {e} ({:?})", item.file_name, e.raw_os_error());
                    core.update_item(&item.id, |i| {
                        i.status = ItemStatus::Error;
                        i.message = Some(e.to_string());
                    });
                    core.queue_changed("update");
                    return;
                }
            }
        }
        crate::warn!("toujours verrouillé après 2 min : {}", item.file_name);
        core.update_item(&item.id, |i| {
            i.status = ItemStatus::Error;
            i.message = Some("locked".into());
        });
        core.queue_changed("update");
    });
}

#[tauri::command]
pub async fn commit_item(
    core: State<'_, Core>,
    id: String,
    folder: String,
    name: String,
    create: bool,
    open_after: bool,
    choice: i32,
) -> CmdResult<CommitResult> {
    let core: Arc<AppCore> = core.inner().clone();
    let item = core.item(&id).ok_or_else(|| "fichier introuvable".to_string())?;
    let stem = sanitize_component(name.trim());
    if stem.is_empty() {
        return Err("nom vide".into());
    }
    let folder = target_folder(&folder, create)?;
    let src = PathBuf::from(&item.path);
    let (folder2, stem2, ext) = (folder.clone(), stem.clone(), item.ext.clone());
    let res = tauri::async_runtime::spawn_blocking(move || move_no_clobber(&src, &folder2, &stem2, &ext))
        .await
        .map_err(|e| e.to_string())?;
    match res {
        Ok(final_path) => {
            let entry_id = record_success(&core, &item, &final_path, Action::Move, choice, &stem);
            if open_after {
                crate::platform::open_path(&final_path)?;
            }
            Ok(CommitResult { status: "done".into(), path: Some(final_path.to_string_lossy().into_owned()), entry_id: Some(entry_id) })
        }
        Err(e) if is_locked(&e) => {
            crate::info!("verrouillé ({:?}), nouvel essai automatique : {} → {}", e.raw_os_error(), item.file_name, folder.display());
            core.update_item(&id, |i| i.status = ItemStatus::Waiting);
            core.queue_changed("update");
            spawn_retry(core.clone(), item, folder, stem, choice, open_after);
            Ok(CommitResult { status: "waiting".into(), path: None, entry_id: None })
        }
        Err(e) => {
            crate::warn!("échec du rangement de {} : {e} ({:?})", item.file_name, e.raw_os_error());
            Err(e.to_string())
        }
    }
}

/// Extrait une archive dans le dossier choisi, puis envoie l'archive à la corbeille.
#[tauri::command]
pub async fn extract_item(core: State<'_, Core>, id: String, folder: String, name: String, create: bool, choice: i32) -> CmdResult<CommitResult> {
    let core: Arc<AppCore> = core.inner().clone();
    let item = core.item(&id).ok_or_else(|| "fichier introuvable".to_string())?;
    let stem = sanitize_component(name.trim());
    if stem.is_empty() {
        return Err("nom vide".into());
    }
    let folder = target_folder(&folder, create)?;
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let dest = fsops::unique_target(&folder, &stem, "");
    let archive = PathBuf::from(&item.path);
    let (archive2, dest2) = (archive.clone(), dest.clone());
    tauri::async_runtime::spawn_blocking(move || crate::platform::extract_archive(&archive2, &dest2))
        .await
        .map_err(|e| e.to_string())??;
    if let Err(e) = trash::delete(&archive) {
        crate::warn!("archive extraite mais pas mise à la corbeille : {e}");
    }
    let entry_id = record_success(&core, &item, &dest, Action::Extract, choice, &stem);
    Ok(CommitResult { status: "done".into(), path: Some(dest.to_string_lossy().into_owned()), entry_id: Some(entry_id) })
}

/// Envoie le fichier à la corbeille (jamais de suppression définitive).
#[tauri::command]
pub async fn trash_item(core: State<'_, Core>, id: String) -> CmdResult<()> {
    let core: Arc<AppCore> = core.inner().clone();
    let item = core.item(&id).ok_or_else(|| "fichier introuvable".to_string())?;
    let path = PathBuf::from(&item.path);
    tauri::async_runtime::spawn_blocking(move || trash::delete(&path))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    core.remove_item(&id);
    // Les autres fichiers signalés comme doublons de celui-ci ne le sont plus.
    {
        let gone = landing_core::scan::path_key(Path::new(&item.path));
        for i in core.queue.lock().unwrap().iter_mut() {
            if i.duplicate_of.as_deref().map(|d| landing_core::scan::path_key(Path::new(d)) == gone).unwrap_or(false) {
                i.duplicate_of = None;
            }
        }
    }
    core.history.lock().unwrap().add(HistoryEntry {
        id: format!("h{}-{}", now_ms(), &item.id),
        ts: now_ms(),
        action: Action::Trash,
        from: item.path.clone(),
        to: None,
        host: item.host.clone(),
        size: item.size,
        choice: -3,
        first_name: false,
        undone_at: None,
        sources: item.sources.clone(),
        keywords: Vec::new(),
    });
    crate::info!("corbeille : {}", item.file_name);
    core.queue_changed("update");
    let _ = core.app.emit("history-changed", ());
    Ok(())
}

/// Propose de ranger les N derniers téléchargements (essai à la première ouverture).
#[tauri::command]
pub fn try_recent(core: State<'_, Core>, count: usize) -> usize {
    let core: Arc<AppCore> = core.inner().clone();
    let dir = core.downloads();
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
                .filter(|e| !landing_core::download::is_ignored_name(&e.file_name().to_string_lossy()))
                .filter_map(|e| e.metadata().ok().and_then(|m| m.modified().ok()).map(|t| (t, e.path())))
                .collect()
        })
        .unwrap_or_default();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    let picked: Vec<PathBuf> = files
        .into_iter()
        .map(|(_, p)| p)
        .filter(|p| !core.is_queued(p) && !core.is_dismissed(p))
        .take(count)
        .collect();
    let n = picked.len();
    std::thread::spawn(move || {
        for p in picked {
            core.analyze_and_enqueue(&p, "arrival", false);
        }
    });
    n
}

// ---------------------------------------------------------------------------
// Historique
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryView {
    pub id: String,
    pub ts: u64,
    pub action: Action,
    pub original_name: String,
    pub final_name: Option<String>,
    pub from: String,
    pub to: Option<String>,
    pub folder_trail: Option<String>,
    pub host: Option<String>,
    pub size: u64,
    pub undone: bool,
    pub can_undo: bool,
    pub exists: bool,
}

#[tauri::command]
pub fn get_history(core: State<'_, Core>, query: Option<String>, limit: Option<usize>) -> Vec<HistoryView> {
    let q = query.unwrap_or_default().to_lowercase();
    let limit = limit.unwrap_or(400);
    let entries: Vec<HistoryEntry> = core.history.lock().unwrap().entries.iter().rev().cloned().collect();
    let index = core.index.read().unwrap();
    let now = now_ms();
    entries
        .into_iter()
        .filter(|e| {
            q.is_empty()
                || e.from.to_lowercase().contains(&q)
                || e.to.as_deref().map(|t| t.to_lowercase().contains(&q)).unwrap_or(false)
                || e.host.as_deref().map(|h| h.contains(&q)).unwrap_or(false)
        })
        .take(limit)
        .map(|e| {
            let to_path = e.to.as_ref().map(PathBuf::from);
            let exists = to_path.as_ref().map(|p| p.exists()).unwrap_or(false);
            HistoryView {
                id: e.id.clone(),
                ts: e.ts,
                original_name: e.original_name(),
                final_name: to_path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()),
                folder_trail: to_path.as_ref().and_then(|p| p.parent()).map(|f| crate::state::trail_of(&index, f, true)),
                can_undo: e.action == Action::Move && e.undone_at.is_none() && exists && now.saturating_sub(e.ts) < UNDO_WINDOW_MS,
                undone: e.undone_at.is_some(),
                action: e.action.clone(),
                from: e.from.clone(),
                to: e.to.clone(),
                host: e.host.clone(),
                size: e.size,
                exists,
            }
        })
        .collect()
}

/// Remet un fichier rangé dans Téléchargements, sous son nom d'origine, et le
/// replace dans la file « à ranger ».
#[tauri::command]
pub async fn undo_entry(core: State<'_, Core>, id: String) -> CmdResult<()> {
    let core: Arc<AppCore> = core.inner().clone();
    let entry = core.history.lock().unwrap().get(&id).cloned().ok_or_else(|| "entrée introuvable".to_string())?;
    if entry.action != Action::Move || entry.undone_at.is_some() {
        return Err("cette action ne peut pas être annulée".into());
    }
    if now_ms().saturating_sub(entry.ts) >= UNDO_WINDOW_MS {
        return Err("délai d'annulation dépassé (30 jours)".into());
    }
    let current = PathBuf::from(entry.to.clone().unwrap_or_default());
    if !current.exists() {
        return Err("le fichier n'est plus à cet endroit".into());
    }
    let original = PathBuf::from(&entry.from);
    let dir = original.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| core.downloads());
    let (stem, ext) = split_name(&entry.original_name());
    core.mark_self_written(&fsops::unique_target(&dir, &stem, &ext));
    let (c2, d2, s2, e2) = (current.clone(), dir.clone(), stem.clone(), ext.clone());
    let back = tauri::async_runtime::spawn_blocking(move || move_no_clobber(&c2, &d2, &s2, &e2))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    core.mark_self_written(&back);
    core.history.lock().unwrap().mark_undone(&id, now_ms());
    core.rebuild_learned();
    crate::info!("annulé : {} → {}", current.display(), back.display());
    let _ = core.app.emit("history-changed", ());

    // Le fichier revient dans la file, mis de côté (pas de fenêtre surprise).
    let core2 = core.clone();
    std::thread::spawn(move || core2.analyze_and_enqueue(&back, "update", true));
    Ok(())
}

/// N'ouvre que des chemins connus de l'historique ou de la file (défense en profondeur).
fn is_known_path(core: &AppCore, p: &Path) -> bool {
    let k = landing_core::scan::path_key(p);
    let in_history = core.history.lock().unwrap().entries.iter().any(|e| {
        landing_core::scan::path_key(Path::new(&e.from)) == k
            || e.to.as_deref().map(|t| {
                let tk = landing_core::scan::path_key(Path::new(t));
                tk == k || Path::new(t).parent().map(|par| landing_core::scan::path_key(par) == k).unwrap_or(false)
            }).unwrap_or(false)
    });
    in_history || core.queue.lock().unwrap().iter().any(|i| landing_core::scan::path_key(Path::new(&i.path)) == k)
        || core.queue.lock().unwrap().iter().any(|i| i.duplicate_of.as_deref().map(|d| landing_core::scan::path_key(Path::new(d)) == k).unwrap_or(false))
}

#[tauri::command]
pub fn reveal_path(core: State<'_, Core>, path: String) -> CmdResult<()> {
    let p = PathBuf::from(&path);
    if !is_known_path(&core, &p) {
        return Err("chemin inconnu".into());
    }
    crate::platform::reveal_path(&p)
}

#[tauri::command]
pub fn open_path(core: State<'_, Core>, path: String) -> CmdResult<()> {
    let p = PathBuf::from(&path);
    if !is_known_path(&core, &p) {
        return Err("chemin inconnu".into());
    }
    crate::platform::open_path(&p)
}
