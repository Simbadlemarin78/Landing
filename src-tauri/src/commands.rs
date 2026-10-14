//! Commandes appelées par l'interface.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;

use landing_core::fsops::{self, is_locked, move_no_clobber, valid_folder_name};
use landing_core::naming::{sanitize_component, split_name};

use crate::state::{now_ms, AppCore, Core, ItemStatus, PendingItem, RuleProposalView};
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

/// `wide` : l'aperçu du document est ouvert, la fenêtre s'élargit vers la gauche.
#[tauri::command]
pub fn popup_show(app: AppHandle, height: f64, focus: bool, wide: Option<bool>) {
    windows::show_popup(&app, height, focus, wide.unwrap_or(false));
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
pub fn open_history(app: AppHandle, tab: Option<String>) {
    windows::open_main(&app, tab.as_deref().unwrap_or("history"));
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

/// Aperçu du fichier (premières pages, image, début du texte), calculé à la demande.
#[tauri::command]
pub async fn preview_item(core: State<'_, Core>, id: String) -> CmdResult<crate::preview::Preview> {
    let item = core.item(&id).ok_or_else(|| "fichier introuvable".to_string())?;
    let path = PathBuf::from(&item.path);
    tauri::async_runtime::spawn_blocking(move || crate::preview::make(&path)).await.map_err(|e| e.to_string())
}

/// Étape du chemin d'un dossier (« Documents › HEC › Cours »), cliquable.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Crumb {
    pub label: String,
    pub path: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubFolder {
    pub name: String,
    pub path: String,
    pub files: u32,
    pub folders: u32,
    /// Le sous-dossier où ce fichier irait le plus probablement.
    pub likely: bool,
}

/// Un dossier ouvert dans la fenêtre de rangement : son chemin, ses sous-dossiers,
/// ses derniers fichiers (pour le reconnaître).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderView {
    pub path: String,
    pub label: String,
    pub crumbs: Vec<Crumb>,
    pub children: Vec<SubFolder>,
    pub recent: Vec<String>,
    pub parent: Option<String>,
}

/// Fichiers et sous-dossiers visibles d'un dossier (au plus `cap` de chaque, pour rester rapide).
fn count_entries(dir: &Path, cap: u32) -> (u32, u32) {
    let (mut files, mut folders) = (0u32, 0u32);
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let Ok(md) = e.metadata() else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            if md.is_dir() {
                if !landing_core::scan::is_skipped_dir(&name, &md) {
                    folders += 1;
                }
            } else if !landing_core::download::is_ignored_name(&name) {
                files += 1;
            }
            if files >= cap && folders >= cap {
                break;
            }
        }
    }
    (files.min(cap), folders.min(cap))
}

/// Ouvre un dossier dans la fenêtre de rangement : pour descendre d'un cran sous un
/// dossier proposé, ou y créer un sous-dossier, avant de ranger.
#[tauri::command]
pub async fn list_folder(core: State<'_, Core>, id: String, path: String) -> CmdResult<FolderView> {
    let core: Arc<AppCore> = core.inner().clone();
    let item = core.item(&id).ok_or_else(|| "fichier introuvable".to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        let dir = PathBuf::from(&path);
        if !dir.is_dir() {
            return Err("ce dossier n'existe plus".to_string());
        }
        // Sous-dossiers et derniers fichiers.
        let mut children: Vec<(String, PathBuf)> = Vec::new();
        let mut files: Vec<(String, u64)> = Vec::new();
        for e in std::fs::read_dir(&dir).map_err(|e| e.to_string())?.flatten() {
            let Ok(md) = e.metadata() else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            if md.is_dir() {
                if !landing_core::scan::is_skipped_dir(&name, &md) {
                    children.push((name, e.path()));
                }
            } else if !landing_core::download::is_ignored_name(&name) {
                let mtime = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
                files.push((name, mtime));
            }
        }
        children.sort_by_key(|(n, _)| landing_core::text::fold(n));
        files.sort_by(|a, b| b.1.cmp(&a.1));

        // Le sous-dossier le plus probable pour ce fichier, d'après le moteur.
        let paths: Vec<PathBuf> = children.iter().map(|(_, p)| p.clone()).collect();
        let rates = core.rate_folders(&item, &paths);
        let likely = rates
            .iter()
            .enumerate()
            .filter(|(_, (evidence, _))| *evidence >= 0.6)
            .max_by(|a, b| a.1 .1.partial_cmp(&b.1 .1).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(i, _)| i);
        let mut subs: Vec<SubFolder> = children
            .iter()
            .enumerate()
            .map(|(i, (name, p))| {
                let (files, folders) = count_entries(p, 999);
                SubFolder { name: name.clone(), path: p.to_string_lossy().into_owned(), files, folders, likely: Some(i) == likely }
            })
            .collect();
        // Le plus probable en tête, les autres dans l'ordre alphabétique.
        if let Some(i) = likely {
            let s = subs.remove(i);
            subs.insert(0, s);
        }

        // Chemin depuis la racine (« Documents › HEC › Cours »).
        let index = core.index.read().unwrap();
        let root = index.roots.iter().filter(|r| fsops::is_inside(&dir, &r.path)).max_by_key(|r| r.path.as_os_str().len());
        let mut crumbs: Vec<Crumb> = Vec::new();
        match root {
            Some(r) => {
                crumbs.push(Crumb { label: crate::state::root_label(r), path: r.path.to_string_lossy().into_owned() });
                let mut acc = r.path.clone();
                if let Ok(rel) = dir.strip_prefix(&r.path) {
                    for c in rel.components() {
                        acc.push(c);
                        crumbs.push(Crumb { label: c.as_os_str().to_string_lossy().into_owned(), path: acc.to_string_lossy().into_owned() });
                    }
                }
            }
            None => {
                let mut acc = PathBuf::new();
                for c in dir.components() {
                    acc.push(c);
                    if matches!(c, std::path::Component::RootDir) {
                        continue;
                    }
                    let label = c.as_os_str().to_string_lossy().trim_end_matches(['\\', '/']).to_string();
                    crumbs.push(Crumb { label, path: acc.to_string_lossy().into_owned() });
                }
            }
        }
        // On remonte jusqu'à la racine, pas au-delà (ni au-dessus d'un lecteur).
        let parent = if crumbs.len() >= 2 { Some(crumbs[crumbs.len() - 2].path.clone()) } else { None };
        let label = crumbs.last().map(|c| c.label.clone()).unwrap_or_else(|| path.clone());
        Ok(FolderView {
            path: dir.to_string_lossy().into_owned(),
            label,
            crumbs,
            children: subs,
            recent: files.into_iter().take(3).map(|(n, _)| n).collect(),
            parent,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// `start` : dossier où ouvrir la fenêtre de Windows (celui qu'on regarde), sinon la première racine.
#[tauri::command]
pub async fn pick_folder(app: AppHandle, start: Option<String>) -> Option<String> {
    let title = if crate::lang() == "fr" { "Choisir le dossier de destination" } else { "Choose the destination folder" };
    let start = start
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .or_else(|| app.state::<Core>().paths.read().unwrap().roots.first().map(|r| r.path.clone()));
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
    /// Règle automatique à proposer (3e rangement identique).
    pub rule: Option<RuleProposalView>,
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
                    let _ = core.record_success(&item, &final_path, Action::Move, choice, &stem, None);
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
            let entry_id = core.record_success(&item, &final_path, Action::Move, choice, &stem, None);
            if open_after {
                crate::platform::open_path(&final_path)?;
            }
            let rule = core.rule_proposal_after(&item, &final_path);
            Ok(CommitResult { status: "done".into(), path: Some(final_path.to_string_lossy().into_owned()), entry_id: Some(entry_id), rule })
        }
        Err(e) if is_locked(&e) => {
            crate::info!("verrouillé ({:?}), nouvel essai automatique : {} → {}", e.raw_os_error(), item.file_name, folder.display());
            core.update_item(&id, |i| i.status = ItemStatus::Waiting);
            core.queue_changed("update");
            spawn_retry(core.clone(), item, folder, stem, choice, open_after);
            Ok(CommitResult { status: "waiting".into(), path: None, entry_id: None, rule: None })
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
    let entry_id = core.record_success(&item, &dest, Action::Extract, choice, &stem, None);
    Ok(CommitResult { status: "done".into(), path: Some(dest.to_string_lossy().into_owned()), entry_id: Some(entry_id), rule: None })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrashResult {
    /// Entrée d'historique, pour proposer « Annuler » (le fichier sort de la corbeille).
    pub entry_id: String,
}

/// Envoie le fichier à la corbeille (jamais de suppression définitive).
#[tauri::command]
pub async fn trash_item(core: State<'_, Core>, id: String) -> CmdResult<TrashResult> {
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
    let entry_id = format!("h{}-{}", now_ms(), &item.id);
    core.history.lock().unwrap().add(HistoryEntry {
        id: entry_id.clone(),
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
        rule: None,
    });
    crate::info!("corbeille : {}", item.file_name);
    core.queue_changed("update");
    let _ = core.app.emit("history-changed", ());
    Ok(TrashResult { entry_id })
}

/// Sort de la corbeille le fichier qui venait de `original` (le plus récemment supprimé).
fn restore_from_trash(original: &Path) -> Result<(), String> {
    #[cfg(any(windows, all(unix, not(target_os = "macos"))))]
    {
        let parent = original.parent().ok_or_else(|| "chemin invalide".to_string())?;
        let name = original.file_name().ok_or_else(|| "chemin invalide".to_string())?;
        let items = trash::os_limited::list().map_err(|e| e.to_string())?;
        let item = items
            .into_iter()
            .filter(|i| i.name.as_os_str() == name && fsops::same_path(&i.original_parent, parent))
            .max_by_key(|i| i.time_deleted)
            .ok_or_else(|| "le fichier n'est plus dans la corbeille".to_string())?;
        trash::os_limited::restore_all([item]).map_err(|e| e.to_string())
    }
    #[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
    {
        let _ = original;
        Err("restauration impossible sur ce système".into())
    }
}

/// Propose de ranger les N derniers téléchargements (essai à la première ouverture).
#[tauri::command]
pub fn try_recent(core: State<'_, Core>, count: usize) -> usize {
    let core: Arc<AppCore> = core.inner().clone();
    let picked: Vec<PathBuf> = core.waiting_downloads().into_iter().take(count).collect();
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
    /// Rangé par une règle automatique.
    pub auto: bool,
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
                can_undo: e.undone_at.is_none()
                    && now.saturating_sub(e.ts) < UNDO_WINDOW_MS
                    && match e.action {
                        Action::Move => exists,
                        Action::Trash => !Path::new(&e.from).exists(),
                        Action::Extract => false,
                    },
                undone: e.undone_at.is_some(),
                action: e.action.clone(),
                from: e.from.clone(),
                to: e.to.clone(),
                host: e.host.clone(),
                size: e.size,
                exists,
                auto: e.rule.is_some(),
            }
        })
        .collect()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoResult {
    /// Règle mise en pause parce que l'utilisateur a annulé ce qu'elle avait fait.
    pub rule_paused: Option<String>,
}

/// Remet un fichier rangé dans Téléchargements, sous son nom d'origine, et le
/// replace dans la file « à ranger ». Si une règle automatique l'avait rangé, la
/// règle est mise en pause : l'utilisateur n'était pas d'accord.
#[tauri::command]
pub async fn undo_entry(core: State<'_, Core>, id: String) -> CmdResult<UndoResult> {
    let core: Arc<AppCore> = core.inner().clone();
    let entry = core.history.lock().unwrap().get(&id).cloned().ok_or_else(|| "entrée introuvable".to_string())?;
    if entry.action == Action::Extract || entry.undone_at.is_some() {
        return Err("cette action ne peut pas être annulée".into());
    }
    if now_ms().saturating_sub(entry.ts) >= UNDO_WINDOW_MS {
        return Err("délai d'annulation dépassé (30 jours)".into());
    }
    if entry.action == Action::Trash {
        // Le fichier sort de la corbeille et revient à sa place, puis dans la file.
        let original = PathBuf::from(&entry.from);
        if original.exists() {
            return Err("un fichier porte déjà ce nom dans Téléchargements".into());
        }
        core.mark_self_written(&original);
        let o2 = original.clone();
        tauri::async_runtime::spawn_blocking(move || restore_from_trash(&o2)).await.map_err(|e| e.to_string())??;
        core.history.lock().unwrap().mark_undone(&id, now_ms());
        crate::info!("sorti de la corbeille : {}", original.display());
        let _ = core.app.emit("history-changed", ());
        let core2 = core.clone();
        std::thread::spawn(move || core2.analyze_and_enqueue(&original, "update", false));
        return Ok(UndoResult { rule_paused: None });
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

    let mut rule_paused = None;
    if let Some(rule_id) = entry.rule.as_deref() {
        let mut file = core.rules.lock().unwrap();
        if let Some(r) = file.rules.iter_mut().find(|r| r.id == rule_id && r.enabled) {
            r.enabled = false;
            rule_paused = Some(r.label.clone());
            crate::info!("règle « {} » mise en pause après une annulation", r.label);
        }
        file.save(&core.rules_path());
        drop(file);
        let _ = core.app.emit("rules-changed", ());
    }

    // Le fichier revient dans la file, mis de côté (pas de fenêtre surprise).
    let core2 = core.clone();
    std::thread::spawn(move || core2.analyze_and_enqueue(&back, "update", true));
    Ok(UndoResult { rule_paused })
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
