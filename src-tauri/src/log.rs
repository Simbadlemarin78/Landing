//! Journal minimal : console + fichier.
//!
//! En développement, la boucle de dev définit `LANDING_DEV_LOG` (fichier lu par
//! Claude). Sinon, le journal va dans `landing.log` du dossier de données de l'app,
//! tronqué au démarrage s'il dépasse 1 Mo. On n'y écrit jamais le contenu des
//! fichiers de l'utilisateur.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

static LOG_FILE: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn init(default_path: PathBuf) {
    let path = std::env::var_os("LANDING_DEV_LOG").map(PathBuf::from).unwrap_or(default_path);
    if let Ok(md) = std::fs::metadata(&path) {
        if md.len() > 1_000_000 {
            let _ = std::fs::write(&path, b"");
        }
    }
    if let Ok(mut guard) = LOG_FILE.lock() {
        *guard = Some(path);
    }
    // Une panne dans un fil (lecture d'un fichier malformé…) laisse une trace dans le
    // journal, même dans la version installée qui n'a pas de console.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current().name().unwrap_or("?").to_string();
        write("PANIC", &format!("fil {thread} : {info}"));
        default_hook(info);
    }));
}

pub fn write(level: &str, msg: &str) {
    let ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let line = format!("{ms} {level} {msg}\n");
    eprint!("{line}");
    if let Ok(guard) = LOG_FILE.lock() {
        if let Some(p) = guard.as_ref() {
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(p) {
                let _ = f.write_all(line.as_bytes());
            }
        }
    }
}

#[macro_export]
macro_rules! info {
    ($($arg:tt)*) => { $crate::log::write("INFO", &format!($($arg)*)) };
}

#[macro_export]
macro_rules! warn {
    ($($arg:tt)*) => { $crate::log::write("WARN", &format!($($arg)*)) };
}
