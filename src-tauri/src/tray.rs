//! Icône de la zone de notification : compteur de fichiers à ranger, pause, historique.

use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, Runtime};
use tauri_plugin_autostart::ManagerExt;

use crate::state::Core;

const TRAY_ID: &str = "main";

static ICON_IDLE: &[u8] = include_bytes!("../icons/tray.png");
static ICON_PENDING: &[u8] = include_bytes!("../icons/tray-pending.png");

/// Textes du menu (français / anglais).
pub struct Texts {
    pub pending_some: &'static str,
    pub pending_none: &'static str,
    pub history: &'static str,
    pub settings: &'static str,
    pub pause: &'static str,
    pub resume: &'static str,
    pub autostart: &'static str,
    pub quit: &'static str,
    pub tip_idle: &'static str,
    pub tip_pending: &'static str,
    pub tip_paused: &'static str,
}

pub fn texts(lang: &str) -> Texts {
    if lang == "fr" {
        Texts {
            pending_some: "Ranger les fichiers en attente ({n})",
            pending_none: "Aucun fichier en attente",
            history: "Où sont partis mes fichiers",
            settings: "Règles et réglages",
            pause: "Mettre en pause",
            resume: "Reprendre",
            autostart: "Lancer au démarrage de Windows",
            quit: "Quitter Landing",
            tip_idle: "Landing surveille tes téléchargements",
            tip_pending: "Landing : {n} fichier(s) à ranger",
            tip_paused: "Landing est en pause",
        }
    } else {
        Texts {
            pending_some: "File waiting downloads ({n})",
            pending_none: "Nothing waiting",
            history: "Where did my files go",
            settings: "Rules and settings",
            pause: "Pause",
            resume: "Resume",
            autostart: "Start with Windows",
            quit: "Quit Landing",
            tip_idle: "Landing is watching your downloads",
            tip_pending: "Landing: {n} file(s) to file",
            tip_paused: "Landing is paused",
        }
    }
}

fn build_menu<R: Runtime>(app: &AppHandle<R>, count: usize, paused: bool) -> tauri::Result<Menu<R>> {
    let t = texts(&crate::lang());
    let pending_text = if count > 0 { t.pending_some.replace("{n}", &count.to_string()) } else { t.pending_none.to_string() };
    let autostart_on = app.autolaunch().is_enabled().unwrap_or(false);
    let pending = MenuItem::with_id(app, "pending", pending_text, count > 0, None::<&str>)?;
    let history = MenuItem::with_id(app, "history", t.history, true, None::<&str>)?;
    let settings = MenuItem::with_id(app, "settings", t.settings, true, None::<&str>)?;
    let pause = MenuItem::with_id(app, "pause", if paused { t.resume } else { t.pause }, true, None::<&str>)?;
    let autostart = CheckMenuItem::with_id(app, "autostart", t.autostart, true, autostart_on, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", t.quit, true, None::<&str>)?;
    Menu::with_items(
        app,
        &[
            &pending,
            &history,
            &settings,
            &PredefinedMenuItem::separator(app)?,
            &pause,
            &autostart,
            &PredefinedMenuItem::separator(app)?,
            &quit,
        ],
    )
}

pub fn create(app: &AppHandle, count: usize, paused: bool) -> tauri::Result<()> {
    let menu = build_menu(app, count, paused)?;
    TrayIconBuilder::with_id(TRAY_ID)
        .icon(Image::from_bytes(if count > 0 { ICON_PENDING } else { ICON_IDLE })?)
        .tooltip(texts(&crate::lang()).tip_idle)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "pending" => crate::commands::open_queue(app),
            "history" => crate::windows::open_main(app, "history"),
            "settings" => crate::windows::open_main(app, "settings"),
            "pause" => {
                let core = app.state::<Core>();
                let paused = {
                    let mut s = core.settings.lock().unwrap();
                    s.paused = !s.paused;
                    s.save(&core.settings_path());
                    s.paused
                };
                crate::info!("pause : {paused}");
                core.queue_changed("update");
                let _ = app.emit("settings-changed", ());
            }
            "autostart" => {
                let al = app.autolaunch();
                let r = if al.is_enabled().unwrap_or(false) { al.disable() } else { al.enable() };
                if let Err(e) = r {
                    crate::warn!("démarrage automatique : {e}");
                }
                let core = app.state::<Core>();
                core.queue_changed("update");
                let _ = app.emit("settings-changed", ());
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                let app = tray.app_handle();
                let count = app.state::<Core>().queue.lock().unwrap().len();
                if count > 0 {
                    crate::commands::open_queue(app);
                } else {
                    crate::windows::open_main(app, "history");
                }
            }
        })
        .build(app)?;
    Ok(())
}

/// Met à jour l'icône, l'infobulle et le menu.
pub fn update(app: &AppHandle, count: usize, paused: bool) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else { return };
    let t = texts(&crate::lang());
    let tip = if paused {
        t.tip_paused.to_string()
    } else if count > 0 {
        t.tip_pending.replace("{n}", &count.to_string())
    } else {
        t.tip_idle.to_string()
    };
    if let Ok(img) = Image::from_bytes(if count > 0 { ICON_PENDING } else { ICON_IDLE }) {
        let _ = tray.set_icon(Some(img));
    }
    let _ = tray.set_tooltip(Some(tip));
    if let Ok(menu) = build_menu(app, count, paused) {
        let _ = tray.set_menu(Some(menu));
    }
}
