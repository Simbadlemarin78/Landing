//! Reconnaissance de texte (OCR) intégrée à Windows : captures d'écran, photos de
//! documents, PDF scannés. Tout se passe sur le PC, avec les langues installées du
//! profil Windows ; rien n'est envoyé nulle part.
//!
//! Les appels WinRT sont bloquants (`join`) : ce module n'est appelé que depuis les
//! fils de lecture du contenu, jamais depuis l'interface.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

static ENABLED: AtomicBool = AtomicBool::new(true);

/// Réglage « Lire le texte des images et des scans ».
pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Images que Windows décode (WebP et HEIC selon les extensions installées).
pub fn supports_image(ext: &str) -> bool {
    matches!(ext.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "jfif" | "bmp" | "gif" | "tif" | "tiff" | "webp" | "heic")
}

/// Pages d'un PDF scanné lues au maximum.
const PDF_PAGES: u32 = 3;
/// Côté le plus long d'une image soumise à l'OCR (pixels) : au-delà, la lecture
/// devient lente sans gagner en qualité (une page A4 à 240 points par pouce fait
/// environ 1 985 × 2 800 pixels).
const MAX_SIDE: u32 = 2400;
/// Largeur de rendu d'une page de PDF scanné.
const PDF_RENDER_WIDTH: f64 = 1800.0;

/// Texte d'une image (`None` si l'OCR est désactivé, indisponible ou sans résultat).
pub fn image_text(path: &Path) -> Option<String> {
    if !enabled() {
        return None;
    }
    let t = std::time::Instant::now();
    let r = imp::image_text(path);
    crate::info!("OCR de l'image en {} ms", t.elapsed().as_millis());
    keep(r, path)
}

/// Texte d'un PDF sans couche texte (scan), d'après le rendu de ses premières pages.
pub fn pdf_text(path: &Path) -> Option<String> {
    if !enabled() {
        return None;
    }
    let t = std::time::Instant::now();
    let r = imp::pdf_text(path, PDF_PAGES);
    crate::info!("OCR du PDF en {} ms", t.elapsed().as_millis());
    keep(r, path)
}

fn keep(r: Result<String, String>, path: &Path) -> Option<String> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match r {
        Ok(text) if text.split_whitespace().count() >= 3 => {
            crate::info!("OCR : {} mots lus dans {name}", text.split_whitespace().count());
            Some(text)
        }
        Ok(_) => {
            crate::info!("OCR : aucun texte dans {name}");
            None
        }
        Err(e) => {
            crate::info!("OCR impossible sur {name} : {e}");
            None
        }
    }
}

#[cfg(windows)]
mod imp {
    use std::path::Path;

    use windows::core::{Interface, HSTRING};
    use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
    use windows::Graphics::Imaging::{
        BitmapAlphaMode, BitmapDecoder, BitmapInterpolationMode, BitmapPixelFormat, BitmapTransform, ColorManagementMode,
        ExifOrientationMode, SoftwareBitmap,
    };
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::{IRandomAccessStream, InMemoryRandomAccessStream};
    use windows::Storage::{FileAccessMode, StorageFile};

    use super::PDF_RENDER_WIDTH;

    type R<T> = windows::core::Result<T>;

    fn open(path: &Path) -> R<StorageFile> {
        StorageFile::GetFileFromPathAsync(&HSTRING::from(&*path.to_string_lossy()))?.join()
    }

    /// Décode une image, réduite si besoin à la taille maximale acceptée par l'OCR.
    fn decode(stream: &IRandomAccessStream, max_dim: u32) -> R<Option<SoftwareBitmap>> {
        let decoder = BitmapDecoder::CreateAsync(stream)?.join()?;
        let (w, h) = (decoder.PixelWidth()?, decoder.PixelHeight()?);
        // Icônes, pictogrammes : rien à lire.
        if w < 80 || h < 24 {
            return Ok(None);
        }
        let transform = BitmapTransform::new()?;
        let largest = w.max(h);
        if largest > max_dim {
            let scale = max_dim as f64 / largest as f64;
            transform.SetScaledWidth(((w as f64 * scale).floor() as u32).max(1))?;
            transform.SetScaledHeight(((h as f64 * scale).floor() as u32).max(1))?;
            transform.SetInterpolationMode(BitmapInterpolationMode::Fant)?;
        }
        let bitmap = decoder
            .GetSoftwareBitmapTransformedAsync(
                BitmapPixelFormat::Bgra8,
                BitmapAlphaMode::Premultiplied,
                &transform,
                ExifOrientationMode::RespectExifOrientation,
                ColorManagementMode::DoNotColorManage,
            )?
            .join()?;
        Ok(Some(bitmap))
    }

    /// Texte reconnu, une ligne par ligne du document.
    fn recognize(engine: &OcrEngine, bitmap: &SoftwareBitmap) -> R<String> {
        let result = engine.RecognizeAsync(bitmap)?.join()?;
        let lines = result.Lines()?;
        let mut out = String::new();
        for i in 0..lines.Size()? {
            out.push_str(&lines.GetAt(i)?.Text()?.to_string_lossy());
            out.push('\n');
        }
        Ok(out)
    }

    fn engine() -> Result<(OcrEngine, u32), String> {
        let engine = OcrEngine::TryCreateFromUserProfileLanguages().map_err(|e| format!("aucune langue de reconnaissance installée ({e})"))?;
        let max_dim = OcrEngine::MaxImageDimension().unwrap_or(super::MAX_SIDE).clamp(800, super::MAX_SIDE);
        Ok((engine, max_dim))
    }

    pub fn image_text(path: &Path) -> Result<String, String> {
        let (engine, max_dim) = engine()?;
        let run = || -> R<String> {
            let stream = open(path)?.OpenAsync(FileAccessMode::Read)?.join()?;
            match decode(&stream, max_dim)? {
                Some(bitmap) => recognize(&engine, &bitmap),
                None => Ok(String::new()),
            }
        };
        run().map_err(|e| e.to_string())
    }

    pub fn pdf_text(path: &Path, max_pages: u32) -> Result<String, String> {
        let (engine, max_dim) = engine()?;
        let run = || -> R<String> {
            let doc = PdfDocument::LoadFromFileAsync(&open(path)?)?.join()?;
            let mut out = String::new();
            for i in 0..doc.PageCount()?.min(max_pages) {
                let page = doc.GetPage(i)?;
                // Largeur fixe (~220 points par pouce pour une page A4), quelle que soit la
                // taille déclarée de la page : un scan déclare souvent des pages immenses.
                let size = page.Size()?;
                let ratio = if size.Width > 0.0 { (size.Height / size.Width) as f64 } else { 1.414 };
                let mut width = PDF_RENDER_WIDTH;
                if width * ratio > max_dim as f64 {
                    width = max_dim as f64 / ratio;
                }
                let width = width.max(400.0) as u32;
                let options = PdfPageRenderOptions::new()?;
                options.SetDestinationWidth(width)?;
                let stream = InMemoryRandomAccessStream::new()?;
                page.RenderWithOptionsToStreamAsync(&stream, &options)?.join()?;
                stream.Seek(0)?;
                let stream: IRandomAccessStream = stream.cast()?;
                if let Some(bitmap) = decode(&stream, max_dim)? {
                    out.push_str(&recognize(&engine, &bitmap)?);
                    out.push('\n');
                }
            }
            Ok(out)
        };
        run().map_err(|e| e.to_string())
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::Path;

    pub fn image_text(_path: &Path) -> Result<String, String> {
        Err("OCR disponible sous Windows seulement".into())
    }

    pub fn pdf_text(_path: &Path, _max_pages: u32) -> Result<String, String> {
        Err("OCR disponible sous Windows seulement".into())
    }
}
