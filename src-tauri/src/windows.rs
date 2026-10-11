//! Fenêtres : la fenêtre de rangement (préchargée, cachée) et la fenêtre principale
//! (historique, règles, réglages).
//!
//! La fenêtre de rangement est créée au démarrage et reste chargée en mémoire :
//! l'afficher est alors quasi instantané (objectif < 0,5 s), alors que créer une
//! fenêtre web à la demande prendrait plusieurs centaines de millisecondes.

use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};

use crate::platform;

pub const POPUP: &str = "popup";
pub const HISTORY: &str = "history";
/// Largeur de la fenêtre de rangement (pixels logiques).
pub const POPUP_WIDTH: f64 = 392.0;
/// Largeur ajoutée à gauche quand l'aperçu du document est ouvert.
pub const PREVIEW_WIDTH: f64 = 380.0;
const POPUP_MARGIN: f64 = 12.0;

fn hwnd(w: &WebviewWindow) -> Option<isize> {
    #[cfg(windows)]
    {
        return w.hwnd().ok().map(|h| h.0 as isize);
    }
    #[allow(unreachable_code)]
    {
        let _ = w;
        None
    }
}

pub fn create_popup(app: &AppHandle) -> tauri::Result<()> {
    let w = WebviewWindowBuilder::new(app, POPUP, WebviewUrl::App("popup.html".into()))
        .title("Landing")
        .inner_size(POPUP_WIDTH, 320.0)
        .resizable(false)
        .decorations(false)
        .skip_taskbar(true)
        .always_on_top(true)
        .visible(false)
        .focused(false)
        .shadow(true)
        .build()?;
    let app2 = app.clone();
    w.on_window_event(move |e| {
        // Alt+F4 ne détruit pas la fenêtre préchargée : il la cache (« plus tard »).
        if let WindowEvent::CloseRequested { api, .. } = e {
            api.prevent_close();
            hide_popup(&app2);
        }
    });
    Ok(())
}

/// Affiche la fenêtre de rangement en bas à droite, à la hauteur demandée par
/// l'interface. Sans `focus`, elle apparaît sans prendre le clavier. Avec `wide`,
/// l'aperçu du document s'ajoute à gauche : la fenêtre garde son bord droit.
pub fn show_popup(app: &AppHandle, height: f64, focus: bool, wide: bool) {
    let Some(w) = app.get_webview_window(POPUP) else { return };
    let scale = w.scale_factor().unwrap_or(1.0);
    let width = if wide { POPUP_WIDTH + PREVIEW_WIDTH } else { POPUP_WIDTH };
    let height = height.clamp(120.0, if wide { 760.0 } else { 640.0 });
    let (wp, hp) = ((width * scale).round() as i32, (height * scale).round() as i32);
    let margin = (POPUP_MARGIN * scale).round() as i32;

    if let (Some(h), Some((_, top, right, bottom))) = (hwnd(&w), platform::work_area()) {
        // Jamais plus haute que l'écran (petits écrans de portable).
        let hp = hp.min(bottom - top - 2 * margin);
        platform::show_without_focus(h, right - wp - margin, bottom - hp - margin, wp, hp);
        if focus {
            platform::focus(h);
        }
        return;
    }
    // Repli (autres systèmes) : API de Tauri.
    let _ = w.set_size(tauri::LogicalSize::new(width, height));
    if let Ok(Some(m)) = w.current_monitor() {
        let size = m.size();
        let pos = m.position();
        let _ = w.set_position(tauri::PhysicalPosition::new(
            pos.x + size.width as i32 - wp - margin,
            pos.y + size.height as i32 - hp - margin * 5,
        ));
    }
    let _ = w.show();
    if focus {
        let _ = w.set_focus();
    }
}

pub fn hide_popup(app: &AppHandle) {
    let Some(w) = app.get_webview_window(POPUP) else { return };
    match hwnd(&w) {
        Some(h) => platform::hide(h),
        None => {
            let _ = w.hide();
        }
    }
}

/// Ouvre la fenêtre principale (historique, règles, réglages) sur l'onglet demandé.
pub fn open_main(app: &AppHandle, tab: &str) {
    let tab = match tab {
        "rules" | "settings" => tab,
        _ => "history",
    };
    if let Some(w) = app.get_webview_window(HISTORY) {
        let _ = w.emit("show-tab", tab);
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    // L'onglet d'ouverture est transmis par un script exécuté avant la page.
    let built = WebviewWindowBuilder::new(app, HISTORY, WebviewUrl::App("history.html".into()))
        .initialization_script(&format!("window.__LANDING_TAB = {tab:?};"))
        .title("Landing")
        .inner_size(880.0, 660.0)
        .min_inner_size(560.0, 440.0)
        .center()
        .build();
    if let Err(e) = built {
        crate::warn!("fenêtre principale : {e}");
    }
}
