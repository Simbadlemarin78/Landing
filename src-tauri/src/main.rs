//! Landing : chaque téléchargement rangé et bien nommé en un clic.
//!
//! Architecture :
//! - `landing-core` (crate séparé, sans dépendance) : toute la logique métier, testée ;
//! - `state` : file d'attente, index, apprentissage, historique ;
//! - `watcher` : surveillance du dossier Téléchargements ;
//! - `windows` / `tray` : fenêtre de rangement, historique, icône ;
//! - `commands` : ce que l'interface (dossier `ui/`) peut demander.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod content;
mod deep;
mod explain;
mod log;
mod manage;
mod ocr;
mod platform;
mod preview;
mod state;
mod store;
mod tray;
mod watcher;
mod windows;

use std::sync::RwLock;
use std::time::Duration;

use tauri::{Manager, RunEvent};

use state::{AppCore, Core, KnownPaths};
use store::{History, Settings};

static LANG: RwLock<String> = RwLock::new(String::new());

/// Langue de l'interface : `fr` ou `en`.
pub fn lang() -> String {
    let l = LANG.read().unwrap();
    if l.is_empty() {
        drop(l);
        set_lang("auto");
        return LANG.read().unwrap().clone();
    }
    l.clone()
}

/// Applique le réglage de langue : `auto` (celle de Windows), `fr` ou `en`.
pub fn set_lang(pref: &str) {
    let l = match pref {
        "fr" | "en" => pref.to_string(),
        _ if platform::system_language() == "fr" => "fr".to_string(),
        _ => "en".to_string(),
    };
    *LANG.write().unwrap() = l;
}

fn main() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            // Relancer l'app ouvre l'historique plutôt qu'une seconde instance.
            windows::open_main(app, "history");
        }))
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, None))
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let handle = app.handle().clone();
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            log::init(data_dir.join("landing.log"));

            let mut settings = Settings::load(&data_dir.join("settings.json"));
            set_lang(&settings.language);
            ocr::set_enabled(settings.ocr);
            crate::info!("démarrage de Landing {} ({})", env!("CARGO_PKG_VERSION"), lang());
            // Version installée, premier lancement : Landing démarre avec Windows (c'est ce
            // qui le rend utile). La bienvenue propose de le désactiver, le menu aussi.
            if !cfg!(debug_assertions) && !settings.autostart_decided {
                use tauri_plugin_autostart::ManagerExt;
                match app.autolaunch().enable() {
                    Ok(()) => crate::info!("démarrage automatique activé (premier lancement)"),
                    Err(e) => crate::warn!("démarrage automatique : {e}"),
                }
                settings.autostart_decided = true;
                settings.save(&data_dir.join("settings.json"));
            }
            let history = History::load(&data_dir.join("history.jsonl"));
            let paths = KnownPaths::detect(data_dir.clone(), &settings.extra_roots);
            crate::info!("téléchargements : {}", paths.downloads.display());
            for r in &paths.roots {
                crate::info!("racine {:?} : {}", r.role, r.path.display());
            }
            let queued = store::load_queue(&data_dir.join("queue.json"));
            let paused = settings.paused;
            let core: Core = AppCore::new(handle.clone(), paths, settings, history);
            app.manage(core.clone());

            windows::create_popup(&handle)?;
            tray::create(&handle, 0, paused)?;

            // Index des dossiers, puis file restaurée, en arrière-plan.
            let c = core.clone();
            std::thread::spawn(move || {
                c.rebuild_index();
                for p in queued {
                    let path = std::path::PathBuf::from(&p);
                    if path.is_file() {
                        c.analyze_and_enqueue(&path, "update", true);
                    }
                }
                c.queue_changed("update");
                // Réindexation périodique (dossiers créés ou renommés hors de Landing).
                loop {
                    std::thread::sleep(Duration::from_secs(15 * 60));
                    c.rebuild_index();
                }
            });

            deep::start(core.clone());
            explain::start(core.clone());
            watcher::start(core);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_bootstrap,
            commands::ui_log,
            commands::mark_welcomed,
            commands::get_queue,
            commands::popup_show,
            commands::popup_hide,
            commands::open_history,
            commands::defer_items,
            commands::dismiss_item,
            commands::open_item,
            commands::preview_item,
            commands::list_folder,
            commands::pick_folder,
            commands::commit_item,
            commands::extract_item,
            commands::trash_item,
            commands::try_recent,
            commands::get_history,
            commands::undo_entry,
            commands::reveal_path,
            commands::open_path,
            manage::get_stats,
            manage::downloads_status,
            manage::tidy_downloads,
            manage::show_queue,
            manage::get_rules,
            manage::accept_rule,
            manage::decline_rule,
            manage::set_rule_enabled,
            manage::delete_rule,
            manage::get_settings,
            manage::update_settings,
            manage::add_root,
            manage::remove_root,
        ])
        .build(tauri::generate_context!())
        .expect("impossible de démarrer Landing");

    app.run(|_app, event| {
        // L'app vit dans la zone de notification : fermer une fenêtre ne la quitte pas.
        if let RunEvent::ExitRequested { api, code, .. } = event {
            if code.is_none() {
                api.prevent_exit();
            }
        }
    });
}
