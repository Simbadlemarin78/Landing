//! Lecture du contenu d'un fichier, en local, avec garde-fous.
//!
//! - Office, OpenDocument, texte, HTML, RTF : `landing_core::extract` (sans dépendance).
//! - PDF : bibliothèque `pdf-extract`, isolée dans un fil (une panne sur un PDF
//!   malformé ne doit jamais faire tomber l'app) et limitée en temps.
//! - Images et PDF scannés : reconnaissance de texte de Windows (`ocr.rs`), pour les
//!   fichiers qui arrivent seulement (trop coûteux pour l'indexation des dossiers).
//! - Jamais de lecture d'un fichier OneDrive « à la demande » (cela le téléchargerait),
//!   ni de fichier trop gros.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use landing_core::extract::{self, Extracted, MAX_TEXT_CHARS};
use landing_core::scan::is_cloud_placeholder;

/// Taille maximale d'un fichier lu (octets).
const MAX_FILE_BYTES: u64 = 30 * 1024 * 1024;
/// Mots lisibles qu'il faut dans une image pour la traiter comme un document.
const OCR_IMAGE_MIN_WORDS: usize = 12;
/// Même seuil pour un PDF scanné, qui est un document par nature.
const OCR_SCAN_MIN_WORDS: usize = 8;

/// Ce module sait-il lire le texte de ce type de fichier (fichier qui arrive) ?
pub fn readable(ext: &str) -> bool {
    readable_for_index(ext) || (crate::ocr::enabled() && crate::ocr::supports_image(ext))
}

/// Types lus pour décrire les dossiers (sans OCR : trop lent pour des centaines de fichiers).
pub fn readable_for_index(ext: &str) -> bool {
    ext.eq_ignore_ascii_case("pdf") || extract::supports(ext)
}

/// Texte d'un PDF : `pdf-extract` d'abord (meilleure qualité), puis `lopdf` en repli
/// sur les 15 premières pages. Les deux sont isolés : une panne sur un PDF malformé
/// ne doit jamais faire tomber l'app.
fn pdf_text(bytes: &[u8], name: &str) -> Option<String> {
    let primary = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| pdf_extract::extract_text_from_mem(bytes)));
    match primary {
        Ok(Ok(text)) if text.split_whitespace().count() >= 5 => return Some(text.chars().take(MAX_TEXT_CHARS).collect()),
        Ok(Ok(_)) => crate::info!("PDF sans texte selon pdf-extract : {name}"),
        Ok(Err(e)) => crate::info!("pdf-extract a échoué sur {name} : {e:?}"),
        Err(_) => crate::warn!("pdf-extract a paniqué sur {name}"),
    }
    let fallback = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Option<String> {
        let doc = lopdf::Document::load_mem(bytes).ok()?;
        let pages: Vec<u32> = doc.get_pages().keys().take(15).cloned().collect();
        doc.extract_text(&pages).ok()
    }));
    match fallback {
        Ok(Some(text)) if text.split_whitespace().count() >= 5 => {
            crate::info!("PDF lu par la méthode de repli : {name}");
            Some(text.chars().take(MAX_TEXT_CHARS).collect())
        }
        _ => {
            crate::info!("PDF illisible (probablement un scan) : {name}");
            None
        }
    }
}

/// Titre déclaré dans les propriétés d'un PDF (dictionnaire Info), s'il existe.
fn pdf_title(bytes: &[u8]) -> Option<String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Option<String> {
        let doc = lopdf::Document::load_mem(bytes).ok()?;
        let info = match doc.trailer.get(b"Info").ok()? {
            lopdf::Object::Reference(id) => doc.get_object(*id).ok()?,
            other => other,
        };
        let title = info.as_dict().ok()?.get(b"Title").ok()?;
        let raw = match title {
            lopdf::Object::String(bytes, _) => bytes.clone(),
            _ => return None,
        };
        let text = if raw.starts_with(&[0xFE, 0xFF]) {
            let units: Vec<u16> = raw[2..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
            String::from_utf16_lossy(&units)
        } else {
            raw.iter().map(|&b| b as char).collect()
        };
        let t = text.trim().to_string();
        (!t.is_empty()).then_some(t)
    }))
    .ok()
    .flatten()
}

/// Lit le texte d'un fichier (bloquant). `None` si illisible, trop gros ou dans le cloud.
pub fn read(path: &Path) -> Option<Extracted> {
    read_with(path, true)
}

/// `allow_ocr` : images et PDF scannés passent par la reconnaissance de texte.
fn read_with(path: &Path, allow_ocr: bool) -> Option<Extracted> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    let image = crate::ocr::supports_image(&ext);
    if !(readable_for_index(&ext) || (allow_ocr && image)) {
        return None;
    }
    let md = std::fs::metadata(path).ok()?;
    if !md.is_file() || md.len() == 0 || md.len() > MAX_FILE_BYTES || is_cloud_placeholder(&md) {
        return None;
    }
    if image {
        let text = crate::ocr::image_text(path)?;
        // Photo avec trois mots de panneau, capture d'écran d'une vidéo : des débris qui
        // donneraient un nom absurde (« Ni NON »). On ne garde que du vrai texte.
        if !landing_core::naming::looks_like_document(&text, OCR_IMAGE_MIN_WORDS) {
            crate::info!("OCR : texte trop pauvre pour servir ({} mots), ignoré", text.split_whitespace().count());
            return None;
        }
        return Some(Extracted { text: text.chars().take(MAX_TEXT_CHARS).collect(), title: None });
    }
    let bytes = std::fs::read(path).ok()?;
    if ext == "pdf" {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let title = pdf_title(&bytes);
        let text = match pdf_text(&bytes, &name) {
            Some(t) => t,
            None if allow_ocr => {
                let text = crate::ocr::pdf_text(path)?;
                if !landing_core::naming::looks_like_document(&text, OCR_SCAN_MIN_WORDS) {
                    crate::info!("OCR : scan illisible ({} mots), ignoré", text.split_whitespace().count());
                    return None;
                }
                text.chars().take(MAX_TEXT_CHARS).collect()
            }
            None => return None,
        };
        Some(Extracted { text, title })
    } else {
        extract::extract_from_bytes(&ext, &bytes)
    }
}

fn spawn_read(path: PathBuf, allow_ocr: bool) -> mpsc::Receiver<Option<Extracted>> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("landing-content".into())
        .spawn(move || {
            let _ = tx.send(read_with(&path, allow_ocr));
        })
        .ok();
    rx
}

/// Lit le texte dans un fil séparé ; le résultat arrive sur le canal renvoyé.
pub fn read_async(path: PathBuf) -> mpsc::Receiver<Option<Extracted>> {
    spawn_read(path, true)
}

/// Lecture avec délai maximal, sans OCR (pour l'indexation en arrière-plan).
pub fn read_with_timeout(path: PathBuf, timeout: Duration) -> Option<Extracted> {
    spawn_read(path, false).recv_timeout(timeout).ok().flatten()
}
