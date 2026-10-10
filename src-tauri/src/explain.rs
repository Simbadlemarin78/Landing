//! Diagnostic du moteur, uniquement dans les versions de développement.
//!
//! Déposer un fichier texte contenant un chemin dans `.dev\explain\` : l'app y
//! écrit `<nom>.out.txt` avec la source, le contenu lu, les noms proposés et le
//! détail du score des meilleurs dossiers. Lecture seule : rien n'est déplacé.

use std::path::PathBuf;
use std::time::Duration;

use crate::state::Core;

pub fn start(core: Core) {
    if !cfg!(debug_assertions) {
        return;
    }
    let Some(log) = std::env::var_os("LANDING_DEV_LOG").map(PathBuf::from) else { return };
    let Some(dir) = log.parent().map(|p| p.join("explain")) else { return };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    std::thread::Builder::new()
        .name("landing-explain".into())
        .spawn(move || loop {
            std::thread::sleep(Duration::from_millis(800));
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if !name.ends_with(".txt") || name.ends_with(".out.txt") {
                    continue;
                }
                let target = std::fs::read_to_string(&p).unwrap_or_default().trim().trim_start_matches('\u{feff}').to_string();
                let _ = std::fs::remove_file(&p);
                if target.is_empty() {
                    continue;
                }
                let report = core.explain(std::path::Path::new(&target));
                let out = p.with_file_name(name.replace(".txt", ".out.txt"));
                let _ = std::fs::write(out, report);
            }
        })
        .ok();
}
