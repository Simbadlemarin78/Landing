//! Appels système, isolés ici pour garder le reste portable (Mac plus tard).
//!
//! Sous Windows, les fonctions Win32 sont déclarées à la main : quelques appels
//! stables depuis Windows 2000, sans dépendre d'une version de crate.

use std::path::Path;

use landing_core::zone::{parse_zone_identifier, ZoneInfo};

/// Contenu brut du flux `Zone.Identifier` (diagnostic).
pub fn read_zone_raw(path: &Path) -> Option<String> {
    #[cfg(windows)]
    {
        let ads = format!("{}:Zone.Identifier", path.display());
        return std::fs::read(ads).ok().map(|b| String::from_utf8_lossy(&b).into_owned());
    }
    #[allow(unreachable_code)]
    {
        let _ = path;
        None
    }
}

/// Lit le site d'origine d'un téléchargement (flux `Zone.Identifier`).
pub fn read_zone(path: &Path) -> ZoneInfo {
    #[cfg(windows)]
    {
        let ads = format!("{}:Zone.Identifier", path.display());
        if let Ok(bytes) = std::fs::read(ads) {
            // Les navigateurs écrivent de l'ASCII/UTF-8 ; certains outils de l'UTF-16.
            let text = if bytes.len() >= 2 && (bytes[0] == 0xFF && bytes[1] == 0xFE || bytes.iter().skip(1).step_by(2).take(8).all(|b| *b == 0)) {
                let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                String::from_utf16_lossy(&units)
            } else {
                String::from_utf8_lossy(&bytes).into_owned()
            };
            return parse_zone_identifier(&text);
        }
    }
    let _ = path;
    ZoneInfo::default()
}

#[cfg(windows)]
mod win {
    use std::ffi::{c_void, OsStr};
    use std::os::windows::ffi::OsStrExt;

    pub type Hwnd = isize;

    #[repr(C)]
    #[derive(Default)]
    pub struct Rect {
        pub left: i32,
        pub top: i32,
        pub right: i32,
        pub bottom: i32,
    }

    #[link(name = "user32")]
    extern "system" {
        pub fn SetWindowPos(hwnd: Hwnd, after: Hwnd, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
        pub fn ShowWindow(hwnd: Hwnd, cmd: i32) -> i32;
        pub fn SetForegroundWindow(hwnd: Hwnd) -> i32;
        pub fn SystemParametersInfoW(action: u32, param: u32, pv: *mut c_void, winini: u32) -> i32;
        pub fn IsWindowVisible(hwnd: Hwnd) -> i32;
    }

    #[link(name = "shell32")]
    extern "system" {
        pub fn ShellExecuteW(hwnd: Hwnd, op: *const u16, file: *const u16, params: *const u16, dir: *const u16, show: i32) -> isize;
    }

    #[link(name = "kernel32")]
    extern "system" {
        pub fn GetUserDefaultLocaleName(name: *mut u16, len: i32) -> i32;
    }

    pub const HWND_TOPMOST: Hwnd = -1;
    pub const SWP_NOACTIVATE: u32 = 0x0010;
    pub const SWP_SHOWWINDOW: u32 = 0x0040;
    pub const SW_HIDE: i32 = 0;
    pub const SW_SHOWNORMAL: i32 = 1;
    pub const SPI_GETWORKAREA: u32 = 0x0030;

    pub fn wide(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }
}

/// Zone de travail de l'écran principal (hors barre des tâches), en pixels physiques.
pub fn work_area() -> Option<(i32, i32, i32, i32)> {
    #[cfg(windows)]
    unsafe {
        let mut r = win::Rect::default();
        if win::SystemParametersInfoW(win::SPI_GETWORKAREA, 0, &mut r as *mut _ as *mut std::ffi::c_void, 0) != 0 {
            return Some((r.left, r.top, r.right, r.bottom));
        }
    }
    None
}

/// Affiche une fenêtre au premier plan **sans lui donner le focus** (on ne vole jamais
/// la saisie de l'utilisateur), à la position et taille données en pixels physiques.
pub fn show_without_focus(hwnd: isize, x: i32, y: i32, w: i32, h: i32) -> bool {
    #[cfg(windows)]
    unsafe {
        return win::SetWindowPos(hwnd, win::HWND_TOPMOST, x, y, w, h, win::SWP_NOACTIVATE | win::SWP_SHOWWINDOW) != 0;
    }
    #[allow(unreachable_code)]
    {
        let _ = (hwnd, x, y, w, h);
        false
    }
}

/// Donne le focus clavier à une fenêtre (ouverture voulue par l'utilisateur).
pub fn focus(hwnd: isize) {
    #[cfg(windows)]
    unsafe {
        win::SetForegroundWindow(hwnd);
    }
    let _ = hwnd;
}

pub fn hide(hwnd: isize) {
    #[cfg(windows)]
    unsafe {
        win::ShowWindow(hwnd, win::SW_HIDE);
    }
    let _ = hwnd;
}

pub fn is_visible(hwnd: isize) -> bool {
    #[cfg(windows)]
    unsafe {
        return win::IsWindowVisible(hwnd) != 0;
    }
    #[allow(unreachable_code)]
    {
        let _ = hwnd;
        false
    }
}

/// Ouvre un fichier ou un dossier avec l'application par défaut.
pub fn open_path(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        let op = win::wide(std::ffi::OsStr::new("open"));
        let file = win::wide(path.as_os_str());
        let r = unsafe { win::ShellExecuteW(0, op.as_ptr(), file.as_ptr(), std::ptr::null(), std::ptr::null(), win::SW_SHOWNORMAL) };
        return if r > 32 { Ok(()) } else { Err(format!("ouverture impossible (code {r})")) };
    }
    #[allow(unreachable_code)]
    {
        let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
        std::process::Command::new(opener).arg(path).spawn().map(|_| ()).map_err(|e| e.to_string())
    }
}

/// Ouvre l'Explorateur avec le fichier sélectionné.
pub fn reveal_path(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let target = if path.exists() { path.to_path_buf() } else { path.parent().map(|p| p.to_path_buf()).unwrap_or_default() };
        return std::process::Command::new("explorer.exe")
            .raw_arg(format!("/select,\"{}\"", target.display()))
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string());
    }
    #[allow(unreachable_code)]
    {
        open_path(path.parent().unwrap_or(path))
    }
}

/// Extrait une archive (zip, 7z, tar…) avec l'outil `tar` intégré à Windows 10+.
pub fn extract_archive(archive: &Path, dest: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    let mut cmd = std::process::Command::new("tar");
    cmd.arg("-xf").arg(archive).arg("-C").arg(dest);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Langue de l'interface Windows (`fr`, `en`…).
pub fn system_language() -> String {
    #[cfg(windows)]
    unsafe {
        let mut buf = [0u16; 85];
        let n = win::GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32);
        if n > 1 {
            let s = String::from_utf16_lossy(&buf[..(n - 1) as usize]);
            return s.split('-').next().unwrap_or("fr").to_lowercase();
        }
    }
    std::env::var("LANG").ok().and_then(|l| l.get(0..2).map(|s| s.to_lowercase())).unwrap_or_else(|| "fr".into())
}
