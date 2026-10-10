//! Reconnaître un téléchargement terminé.
//!
//! Chaque navigateur écrit d'abord dans un fichier temporaire, puis le renomme :
//!
//! | Navigateur                     | Pendant le téléchargement                     | À la fin                    |
//! |--------------------------------|-----------------------------------------------|-----------------------------|
//! | Chrome, Edge, Brave, Opera, Arc | `Unconfirmed 123.crdownload` puis `nom.crdownload` | renommé en `nom.ext`  |
//! | Firefox                        | `nom.ext` vide **et** `nom.ext.part`          | `.part` renommé en `nom.ext` |
//! | Anciens / divers               | `.partial`, `.download`, `.tmp`, `.opdownload` | renommé                     |
//!
//! Firefox crée donc un fichier final *vide* dès le début : on l'ignore tant qu'un
//! `.part` voisin existe.

use std::path::{Path, PathBuf};

/// Suffixes de fichiers en cours d'écriture (comparaison insensible à la casse).
const TEMP_SUFFIXES: &[&str] = &[
    ".crdownload",
    ".part",
    ".partial",
    ".download",
    ".tmp",
    ".temp",
    ".opdownload",
    ".!ut",
    ".!qb",
    ".!bt",
    ".aria2",
    ".filepart",
    ".landing-partial",
];

/// Fichiers système à ne jamais proposer.
const IGNORED_NAMES: &[&str] = &["desktop.ini", "thumbs.db", ".ds_store", "icon\r"];

/// Vrai si ce nom correspond à un fichier temporaire, partiel ou système
/// qu'il ne faut jamais proposer de ranger.
pub fn is_ignored_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    if lower.is_empty() || IGNORED_NAMES.contains(&lower.as_str()) {
        return true;
    }
    // Verrous Office / LibreOffice et fichiers cachés Unix.
    if lower.starts_with("~$") || lower.starts_with(".~lock.") || lower.starts_with('.') {
        return true;
    }
    if lower.ends_with('~') {
        return true;
    }
    TEMP_SUFFIXES.iter().any(|s| lower.ends_with(s))
}

/// Chemins des fichiers partiels qui, s'ils existent, signifient que `path`
/// n'est pas encore terminé (cas Firefox et autres).
pub fn partial_siblings(path: &Path) -> Vec<PathBuf> {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return Vec::new();
    };
    let dir = path.parent().unwrap_or_else(|| Path::new(""));
    [".part", ".crdownload", ".download", ".partial"]
        .iter()
        .map(|s| dir.join(format!("{name}{s}")))
        .collect()
}

/// Observation de la taille d'un fichier à un instant donné.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SizeSample {
    pub len: u64,
    /// Date de modification en millisecondes depuis l'époque Unix.
    pub modified_ms: u128,
}

/// Décide si un fichier est prêt à partir de deux observations espacées dans le temps.
///
/// `arrived_by_rename` : le fichier est apparu par renommage (fin de téléchargement
/// d'un navigateur), il est donc complet sans attendre.
pub fn is_settled(arrived_by_rename: bool, first: SizeSample, second: SizeSample) -> bool {
    if arrived_by_rename {
        return true;
    }
    first == second
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temporary_names_are_ignored() {
        for n in [
            "Unconfirmed 381829.crdownload",
            "rapport.pdf.crdownload",
            "rapport.pdf.part",
            "setup.exe.partial",
            "~$Rapport.docx",
            ".~lock.budget.ods#",
            "desktop.ini",
            "Thumbs.db",
            ".hidden",
            "film.mkv.!qB",
            "x.landing-partial",
        ] {
            assert!(is_ignored_name(n), "{n} devrait être ignoré");
        }
        for n in ["rapport.pdf", "Facture EDF.pdf", "setup.exe", "photo.HEIC", "notes"] {
            assert!(!is_ignored_name(n), "{n} ne devrait pas être ignoré");
        }
    }

    #[test]
    fn firefox_part_sibling() {
        let s = partial_siblings(Path::new("/dl/rapport.pdf"));
        assert!(s.contains(&PathBuf::from("/dl/rapport.pdf.part")));
    }

    #[test]
    fn settled_logic() {
        let a = SizeSample { len: 10, modified_ms: 1 };
        let b = SizeSample { len: 20, modified_ms: 2 };
        assert!(is_settled(true, a, b));
        assert!(!is_settled(false, a, b));
        assert!(is_settled(false, a, a));
    }
}
