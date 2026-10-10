//! Opérations sur les fichiers, avec une règle absolue : **ne jamais écraser, ne jamais perdre**.
//!
//! - Si `Facture.pdf` existe déjà dans le dossier cible, on écrit `Facture (2).pdf`.
//!   La vérification est atomique (le système refuse l'écrasement), pas un simple
//!   « existe-t-il ? » suivi d'un déplacement qui laisserait une fenêtre de course.
//! - Entre deux disques (C: → D:, ou vers une clé USB), un renommage est impossible :
//!   on copie vers un fichier temporaire, on vérifie la taille, on le renomme, et on
//!   ne supprime l'original qu'en dernier. Si l'original est verrouillé, on annule la copie.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use crate::naming::join_name;

/// Nombre maximal de variantes `(n)` essayées avant d'abandonner.
const MAX_VARIANTS: u32 = 999;

/// Nom candidat n°`n` : `Facture.pdf`, `Facture (2).pdf`, `Facture (3).pdf`…
pub fn variant_name(stem: &str, ext: &str, n: u32) -> String {
    if n <= 1 {
        join_name(stem, ext)
    } else {
        join_name(&format!("{stem} ({n})"), ext)
    }
}

/// Premier chemin libre au moment de l'appel (indicatif : le déplacement revérifie).
pub fn unique_target(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    for n in 1..=MAX_VARIANTS {
        let p = dir.join(variant_name(stem, ext, n));
        if fs::symlink_metadata(&p).is_err() {
            return p;
        }
    }
    dir.join(variant_name(stem, ext, MAX_VARIANTS + 1))
}

/// Erreur « le fichier est utilisé par un autre programme » (Windows) ?
pub fn is_locked(e: &io::Error) -> bool {
    // ERROR_ACCESS_DENIED (5), ERROR_SHARING_VIOLATION (32), ERROR_LOCK_VIOLATION (33)
    cfg!(windows) && matches!(e.raw_os_error(), Some(5) | Some(32) | Some(33))
}

/// Erreur « destination sur un autre disque » ?
pub fn is_cross_device(e: &io::Error) -> bool {
    // Windows : ERROR_NOT_SAME_DEVICE (17) ; Unix : EXDEV (18)
    matches!(e.raw_os_error(), Some(17) | Some(18))
}

fn is_already_exists(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::AlreadyExists
        // Windows : ERROR_FILE_EXISTS (80), ERROR_ALREADY_EXISTS (183) ; Unix : EEXIST (17)
        || (cfg!(windows) && matches!(e.raw_os_error(), Some(80) | Some(183)))
        || (cfg!(unix) && e.raw_os_error() == Some(17))
}

#[cfg(windows)]
mod platform {
    use std::ffi::OsStr;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;

    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
    }

    /// Chemin « verbatim » (`\\?\C:\…`) pour dépasser la limite des 260 caractères.
    fn wide_verbatim(p: &Path) -> Vec<u16> {
        let s = p.as_os_str().to_string_lossy().replace('/', "\\");
        let full = if s.starts_with(r"\\?\") {
            s
        } else if let Some(unc) = s.strip_prefix(r"\\") {
            format!(r"\\?\UNC\{unc}")
        } else if s.len() >= 3 && s.as_bytes()[1] == b':' {
            format!(r"\\?\{s}")
        } else {
            s
        };
        OsStr::new(&full).encode_wide().chain(std::iter::once(0)).collect()
    }

    /// Déplace sans jamais remplacer : échoue si `dst` existe déjà.
    pub fn move_no_replace(src: &Path, dst: &Path) -> io::Result<()> {
        let s = wide_verbatim(src);
        let d = wide_verbatim(dst);
        // Sans MOVEFILE_REPLACE_EXISTING : refus atomique si la cible existe.
        // Sans MOVEFILE_COPY_ALLOWED : échec ERROR_NOT_SAME_DEVICE entre disques,
        // que l'appelant gère lui-même pour garder le contrôle.
        let ok = unsafe { MoveFileExW(s.as_ptr(), d.as_ptr(), MOVEFILE_WRITE_THROUGH) };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use std::fs;
    use std::io;
    use std::path::Path;

    /// Déplace sans jamais remplacer : lien dur (refusé si la cible existe), puis
    /// suppression de la source. Repli sur un renommage vérifié si le système de
    /// fichiers ne gère pas les liens durs.
    pub fn move_no_replace(src: &Path, dst: &Path) -> io::Result<()> {
        match fs::hard_link(src, dst) {
            Ok(()) => {
                if let Err(e) = fs::remove_file(src) {
                    let _ = fs::remove_file(dst);
                    return Err(e);
                }
                Ok(())
            }
            Err(e) if e.raw_os_error() == Some(18) => Err(e), // EXDEV
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(e),
            Err(_) => {
                if fs::symlink_metadata(dst).is_ok() {
                    return Err(io::Error::new(io::ErrorKind::AlreadyExists, "destination existante"));
                }
                fs::rename(src, dst)
            }
        }
    }
}

pub use platform::move_no_replace;

/// Déplace `src` dans `dir` sous le nom `stem.ext`, en ajoutant `(2)`, `(3)`… si besoin.
/// Gère les déplacements entre disques. Renvoie le chemin final.
pub fn move_no_clobber(src: &Path, dir: &Path, stem: &str, ext: &str) -> io::Result<PathBuf> {
    if fs::symlink_metadata(src).is_err() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "le fichier source n'existe plus"));
    }
    fs::create_dir_all(dir)?;
    // Même fichier, même nom : rien à faire.
    let first = dir.join(variant_name(stem, ext, 1));
    if same_path(src, &first) {
        return Ok(first);
    }
    let mut n = 1;
    while n <= MAX_VARIANTS {
        let candidate = dir.join(variant_name(stem, ext, n));
        if same_path(src, &candidate) {
            return Ok(candidate);
        }
        match move_no_replace(src, &candidate) {
            Ok(()) => return Ok(candidate),
            Err(e) if is_already_exists(&e) => n += 1,
            Err(e) if is_cross_device(&e) => return copy_then_remove(src, dir, stem, ext),
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "trop de fichiers portent déjà ce nom"))
}

/// Déplacement entre disques : copie vérifiée puis suppression de l'original.
fn copy_then_remove(src: &Path, dir: &Path, stem: &str, ext: &str) -> io::Result<PathBuf> {
    let tmp = unique_target(dir, &format!(".{stem}"), "landing-partial");
    // `fs::copy` utilise CopyFileExW sous Windows : les flux alternatifs (marque du Web) suivent.
    let copied = fs::copy(src, &tmp)?;
    let expected = fs::metadata(src)?.len();
    if copied != expected {
        let _ = fs::remove_file(&tmp);
        return Err(io::Error::new(io::ErrorKind::Other, "copie incomplète, opération annulée"));
    }
    let mut n = 1;
    let final_path = loop {
        if n > MAX_VARIANTS {
            let _ = fs::remove_file(&tmp);
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, "trop de fichiers portent déjà ce nom"));
        }
        let candidate = dir.join(variant_name(stem, ext, n));
        match move_no_replace(&tmp, &candidate) {
            Ok(()) => break candidate,
            Err(e) if is_already_exists(&e) => n += 1,
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                return Err(e);
            }
        }
    };
    if let Err(e) = fs::remove_file(src) {
        // L'original est verrouillé : on retire la copie pour ne pas créer de doublon.
        let _ = fs::remove_file(&final_path);
        return Err(e);
    }
    Ok(final_path)
}

/// Compare deux chemins sans tenir compte de la casse sous Windows.
pub fn same_path(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.to_string_lossy().to_lowercase().replace('/', "\\") == b.to_string_lossy().to_lowercase().replace('/', "\\")
    } else {
        a == b
    }
}

/// `child` est-il à l'intérieur de `parent` (ou égal) ?
pub fn is_inside(child: &Path, parent: &Path) -> bool {
    if cfg!(windows) {
        let c = child.to_string_lossy().to_lowercase().replace('/', "\\");
        let p = parent.to_string_lossy().to_lowercase().replace('/', "\\");
        let p = p.trim_end_matches('\\');
        c == p || c.starts_with(&format!("{p}\\"))
    } else {
        child.starts_with(parent)
    }
}

/// Contenu strictement identique (taille puis octets) ?
pub fn files_identical(a: &Path, b: &Path) -> io::Result<bool> {
    let (ma, mb) = (fs::metadata(a)?, fs::metadata(b)?);
    if ma.len() != mb.len() {
        return Ok(false);
    }
    let mut fa = io::BufReader::with_capacity(1 << 16, fs::File::open(a)?);
    let mut fb = io::BufReader::with_capacity(1 << 16, fs::File::open(b)?);
    let mut ba = vec![0u8; 1 << 16];
    let mut bb = vec![0u8; 1 << 16];
    loop {
        let na = read_full(&mut fa, &mut ba)?;
        let nb = read_full(&mut fb, &mut bb)?;
        if na != nb || ba[..na] != bb[..nb] {
            return Ok(false);
        }
        if na == 0 {
            return Ok(true);
        }
    }
}

fn read_full<R: Read>(r: &mut R, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match r.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

/// Valide un nom de dossier saisi par l'utilisateur.
pub fn valid_folder_name(name: &str) -> bool {
    let n = name.trim();
    !n.is_empty() && n != "." && n != ".." && crate::naming::sanitize_component(n) == n
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn variants() {
        assert_eq!(variant_name("Facture", "pdf", 1), "Facture.pdf");
        assert_eq!(variant_name("Facture", "pdf", 2), "Facture (2).pdf");
        assert_eq!(variant_name("README", "", 3), "README (3)");
    }

    #[test]
    fn moves_and_never_overwrites() {
        let t = TempDir::new("move");
        let src1 = t.file("dl/Facture.pdf", b"nouvelle");
        let existing = t.file("docs/Facture.pdf", b"ancienne");
        let dest = t.path().join("docs");

        let p1 = move_no_clobber(&src1, &dest, "Facture", "pdf").unwrap();
        assert_eq!(p1, dest.join("Facture (2).pdf"));
        assert_eq!(fs::read(&existing).unwrap(), b"ancienne", "l'existant ne doit jamais être modifié");
        assert_eq!(fs::read(&p1).unwrap(), b"nouvelle");
        assert!(!src1.exists());

        let src2 = t.file("dl/Facture.pdf", b"troisieme");
        let p2 = move_no_clobber(&src2, &dest, "Facture", "pdf").unwrap();
        assert_eq!(p2, dest.join("Facture (3).pdf"));
    }

    #[test]
    fn creates_missing_folder_and_renames() {
        let t = TempDir::new("mkdir");
        let src = t.file("dl/scan_0042.pdf", b"x");
        let dest = t.path().join("Documents/Factures/EDF");
        let p = move_no_clobber(&src, &dest, "Facture EDF octobre 2026", "pdf").unwrap();
        assert_eq!(p, dest.join("Facture EDF octobre 2026.pdf"));
        assert!(p.exists());
    }

    #[test]
    fn missing_source_is_an_error() {
        let t = TempDir::new("missing");
        let err = move_no_clobber(&t.path().join("nope.pdf"), t.path(), "x", "pdf").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn identical_files() {
        let t = TempDir::new("ident");
        let a = t.file("a.bin", &vec![7u8; 200_000]);
        let b = t.file("b.bin", &vec![7u8; 200_000]);
        let mut cdata = vec![7u8; 200_000];
        cdata[150_000] = 8;
        let c = t.file("c.bin", &cdata);
        assert!(files_identical(&a, &b).unwrap());
        assert!(!files_identical(&a, &c).unwrap());
    }

    #[test]
    fn inside() {
        assert!(is_inside(Path::new("/a/b/c"), Path::new("/a/b")));
        assert!(!is_inside(Path::new("/a/bc"), Path::new("/a/b")));
    }

    #[test]
    fn folder_names() {
        assert!(valid_folder_name("Factures EDF"));
        assert!(!valid_folder_name("a/b"));
        assert!(!valid_folder_name(".."));
        assert!(!valid_folder_name("  "));
    }
}
