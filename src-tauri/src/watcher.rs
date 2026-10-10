//! Surveillance du dossier Téléchargements.
//!
//! Deux sources d'événements, pour ne rien rater :
//! 1. les notifications du système (instantanées) ;
//! 2. un balayage toutes les 20 s (filet de sécurité si une notification se perd).
//!
//! Un fichier est « arrivé » quand il porte son nom définitif, qu'aucun fichier
//! partiel voisin n'existe (Firefox) et que sa taille est stable — ou immédiatement
//! s'il vient d'être renommé par le navigateur (fin de téléchargement Chrome/Edge).
//! Les fichiers déjà présents au démarrage ne sont jamais proposés spontanément.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant, UNIX_EPOCH};

use notify::event::{ModifyKind, RenameMode};
use notify::{EventKind, RecursiveMode, Watcher};

use landing_core::download::{is_ignored_name, partial_siblings, SizeSample};
use landing_core::scan::path_key;

use crate::state::Core;

const TICK: Duration = Duration::from_millis(150);
const SWEEP_EVERY: Duration = Duration::from_secs(20);
/// Délai de stabilité pour un fichier créé directement (hors renommage).
const SETTLE: Duration = Duration::from_millis(600);
/// Un fichier vide fraîchement renommé peut encore recevoir ses données.
const EMPTY_GRACE: Duration = Duration::from_millis(1500);
const GIVE_UP: Duration = Duration::from_secs(30 * 60);

struct Candidate {
    path: PathBuf,
    by_rename: bool,
    first_seen: Instant,
    last: Option<SizeSample>,
    last_change: Instant,
}

fn sample(md: &std::fs::Metadata) -> SizeSample {
    let modified_ms = md
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis())
        .unwrap_or(0);
    SizeSample { len: md.len(), modified_ms }
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Fichiers présents dans le dossier (noms définitifs uniquement).
fn list_files(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
                .map(|e| e.path())
                .filter(|p| !is_ignored_name(&file_name(p)))
                .collect()
        })
        .unwrap_or_default()
}

/// Démarre la surveillance dans un fil dédié.
pub fn start(core: Core) {
    let dir = core.downloads();
    std::thread::Builder::new()
        .name("landing-watcher".into())
        .spawn(move || run(core, dir))
        .expect("impossible de démarrer la surveillance");
}

fn run(core: Core, dir: PathBuf) {
    let (tx, rx) = mpsc::channel::<Msg>();
    let watcher_dir = dir.clone();
    let mut watcher = match notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Ok(ev) = res else { return };
        let in_dir = |p: &PathBuf| p.parent().map(|d| landing_core::fsops::same_path(d, &watcher_dir)).unwrap_or(false);
        match ev.kind {
            // Fichier parti (déplacé, supprimé, renommé) : il pourra être reproposé s'il revient.
            EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(RenameMode::From)) => {
                for p in ev.paths.into_iter().filter(in_dir) {
                    let _ = tx.send(Msg::Gone(p));
                }
            }
            EventKind::Modify(ModifyKind::Name(RenameMode::Both)) => {
                let mut paths = ev.paths;
                if let Some(to) = paths.pop() {
                    for from in paths.into_iter().filter(in_dir) {
                        let _ = tx.send(Msg::Gone(from));
                    }
                    if in_dir(&to) {
                        let _ = tx.send(Msg::Seen(to, true));
                    }
                }
            }
            EventKind::Modify(ModifyKind::Name(_)) => {
                for p in ev.paths.into_iter().filter(in_dir) {
                    let _ = tx.send(Msg::Seen(p, true));
                }
            }
            EventKind::Create(_) | EventKind::Modify(ModifyKind::Data(_) | ModifyKind::Any) => {
                for p in ev.paths.into_iter().filter(in_dir) {
                    let _ = tx.send(Msg::Seen(p, false));
                }
            }
            _ => {}
        }
    }) {
        Ok(w) => w,
        Err(e) => {
            crate::warn!("surveillance impossible ({e}) : balayage seul");
            return run_sweep_only(core, dir);
        }
    };
    if let Err(e) = watcher.watch(&dir, RecursiveMode::NonRecursive) {
        crate::warn!("surveillance de {} impossible ({e}) : balayage seul", dir.display());
    } else {
        crate::info!("surveillance active : {}", dir.display());
    }

    let mut known: HashSet<String> = list_files(&dir).iter().map(|p| path_key(p)).collect();
    let mut candidates: HashMap<String, Candidate> = HashMap::new();
    let mut last_sweep = Instant::now();

    loop {
        match rx.recv_timeout(TICK) {
            Ok(msg) => {
                handle(&mut candidates, &mut known, msg);
                while let Ok(msg) = rx.try_recv() {
                    handle(&mut candidates, &mut known, msg);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if last_sweep.elapsed() >= SWEEP_EVERY {
            last_sweep = Instant::now();
            for p in list_files(&dir) {
                let k = path_key(&p);
                if !known.contains(&k) && !candidates.contains_key(&k) {
                    candidates.insert(k, Candidate { path: p, by_rename: false, first_seen: Instant::now(), last: None, last_change: Instant::now() });
                }
            }
            // Filet de sécurité : oublie les fichiers qui ne sont plus là.
            known.retain(|k| Path::new(k).exists());
        }
        process(&core, &mut candidates, &mut known);
    }
    drop(watcher);
}

fn run_sweep_only(core: Core, dir: PathBuf) {
    let mut known: HashSet<String> = list_files(&dir).iter().map(|p| path_key(p)).collect();
    let mut candidates: HashMap<String, Candidate> = HashMap::new();
    loop {
        for p in list_files(&dir) {
            let k = path_key(&p);
            if !known.contains(&k) && !candidates.contains_key(&k) {
                candidates.insert(k, Candidate { path: p, by_rename: false, first_seen: Instant::now(), last: None, last_change: Instant::now() });
            }
        }
        process(&core, &mut candidates, &mut known);
        std::thread::sleep(Duration::from_millis(1000));
    }
}

enum Msg {
    /// Fichier apparu ou modifié (`true` : par renommage).
    Seen(PathBuf, bool),
    Gone(PathBuf),
}

fn handle(candidates: &mut HashMap<String, Candidate>, known: &mut HashSet<String>, msg: Msg) {
    match msg {
        Msg::Seen(p, by_rename) => add(candidates, known, p, by_rename),
        Msg::Gone(p) => {
            let k = path_key(&p);
            known.remove(&k);
            candidates.remove(&k);
        }
    }
}

fn add(candidates: &mut HashMap<String, Candidate>, known: &HashSet<String>, path: PathBuf, by_rename: bool) {
    if is_ignored_name(&file_name(&path)) {
        return;
    }
    let k = path_key(&path);
    if known.contains(&k) && !by_rename {
        return; // fichier déjà traité qui est simplement modifié
    }
    let now = Instant::now();
    candidates
        .entry(k)
        .and_modify(|c| {
            c.by_rename |= by_rename;
            c.last_change = now;
        })
        .or_insert(Candidate { path, by_rename, first_seen: now, last: None, last_change: now });
}

fn process(core: &Core, candidates: &mut HashMap<String, Candidate>, known: &mut HashSet<String>) {
    let mut ready: Vec<PathBuf> = Vec::new();
    candidates.retain(|k, c| {
        let Ok(md) = std::fs::metadata(&c.path) else { return false };
        if md.is_dir() {
            known.insert(k.clone());
            return false;
        }
        if c.first_seen.elapsed() > GIVE_UP {
            known.insert(k.clone());
            return false;
        }
        if partial_siblings(&c.path).iter().any(|p| p.exists()) {
            c.last_change = Instant::now();
            c.by_rename = false;
            return true;
        }
        let s = sample(&md);
        let settled = if c.by_rename {
            s.len > 0 || c.first_seen.elapsed() >= EMPTY_GRACE
        } else {
            let stable = c.last == Some(s) && c.last_change.elapsed() >= SETTLE;
            if c.last != Some(s) {
                c.last = Some(s);
                c.last_change = Instant::now();
            }
            stable
        };
        if settled {
            known.insert(k.clone());
            crate::info!("prêt en {} ms (renommage : {}) : {}", c.first_seen.elapsed().as_millis(), c.by_rename, c.path.display());
            ready.push(c.path.clone());
            return false;
        }
        true
    });

    for path in ready {
        if core.is_paused() || core.is_self_written(&path) || core.is_queued(&path) || core.is_dismissed(&path) {
            continue;
        }
        let core = core.clone();
        std::thread::spawn(move || core.analyze_and_enqueue(&path, "arrival", false));
    }
}
