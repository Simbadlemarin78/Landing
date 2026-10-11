//! Aperçu d'un fichier dans la fenêtre de rangement : de quoi voir ce qu'est un
//! `m09mm1cb.pdf` ou un `IMG_4139.jpg` avant de choisir son dossier.
//!
//! - PDF : les premières pages, rendues par Windows (`Windows.Data.Pdf`), y compris
//!   les scans.
//! - Images : l'image réduite (JPEG, PNG, HEIC, WebP selon les codecs installés).
//! - Documents Office, OpenDocument, texte : le début du texte, mis en page.
//! - Archives ZIP : la liste des fichiers qu'elles contiennent.
//! - Le reste (vidéos…) : la vignette de l'Explorateur, s'il en a une.
//!
//! Tout est fait localement, à la demande, et rien n'est gardé sur le disque.

use std::path::Path;
use std::time::Duration;

use serde::Serialize;

/// Pages de PDF montrées au plus.
const PDF_PAGES: u32 = 3;
/// Largeur de rendu d'une page (pixels) : nette à 200 % dans un panneau de 360 pixels.
const PAGE_WIDTH: f64 = 720.0;
/// Côté le plus long d'une image montrée.
const IMAGE_SIDE: u32 = 1000;
/// Caractères de texte montrés.
const TEXT_CHARS: usize = 3000;
/// Archives lues pour en lister le contenu (au-delà, trop long à charger).
const MAX_ARCHIVE_BYTES: u64 = 150 * 1024 * 1024;
/// Fichiers d'une archive listés au plus.
const ARCHIVE_NAMES: usize = 40;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Preview {
    /// Pages d'un PDF, en images (`data:` URL), et leur nombre total.
    Pages { images: Vec<String>, total: u32 },
    /// Une image (`data:` URL).
    Image { image: String },
    /// Début du texte d'un document.
    Text { title: Option<String>, text: String },
    /// Rien à montrer.
    None,
}

/// Aperçu d'un fichier (bloquant : à appeler hors du fil de l'interface).
pub fn make(path: &Path) -> Preview {
    let t = std::time::Instant::now();
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let md = match std::fs::metadata(path) {
        Ok(md) if md.is_file() => md,
        _ => return Preview::None,
    };
    // Un fichier OneDrive « à la demande » serait téléchargé pour l'aperçu : on s'abstient.
    if landing_core::scan::is_cloud_placeholder(&md) {
        return Preview::None;
    }
    let result = if ext == "pdf" {
        imp::pdf_pages(path, PDF_PAGES, PAGE_WIDTH)
            .map(|(pages, total)| Preview::Pages { images: pages.iter().map(|p| data_url("image/jpeg", p)).collect(), total })
            .or_else(|e| {
                crate::info!("aperçu PDF impossible ({e}) : texte à la place");
                text_preview(path).ok_or(e)
            })
    } else if crate::ocr::supports_image(&ext) {
        imp::image(path, IMAGE_SIDE).map(|(mime, bytes)| Preview::Image { image: data_url(mime, &bytes) })
    } else if crate::content::readable_for_index(&ext) {
        text_preview(path).ok_or_else(|| "texte illisible".to_string())
    } else if ext == "zip" && md.len() <= MAX_ARCHIVE_BYTES {
        archive_preview(path).ok_or_else(|| "archive illisible".to_string())
    } else {
        Err(String::new())
    };
    let preview = match result {
        Ok(p) => p,
        // Dernier recours : la vignette que l'Explorateur afficherait.
        Err(_) => imp::thumbnail(path).map(|(mime, bytes)| Preview::Image { image: data_url(mime, &bytes) }).unwrap_or(Preview::None),
    };
    crate::info!(
        "aperçu de {name} en {} ms ({})",
        t.elapsed().as_millis(),
        match &preview {
            Preview::Pages { images, .. } => format!("{} pages", images.len()),
            Preview::Image { .. } => "image".into(),
            Preview::Text { .. } => "texte".into(),
            Preview::None => "aucun".into(),
        }
    );
    preview
}

/// Début du texte du document, nettoyé pour la lecture.
fn text_preview(path: &Path) -> Option<Preview> {
    let x = crate::content::read_with_timeout(path.to_path_buf(), Duration::from_secs(8))?;
    let text = landing_core::text::compose(&x.text);
    let mut out = String::new();
    let mut blank = 0;
    for line in text.lines() {
        let l = line.trim();
        if l.is_empty() {
            blank += 1;
            if blank == 1 && !out.is_empty() {
                out.push('\n');
            }
            continue;
        }
        blank = 0;
        out.push_str(&l.split_whitespace().collect::<Vec<_>>().join(" "));
        out.push('\n');
        if out.chars().count() >= TEXT_CHARS {
            break;
        }
    }
    let out: String = out.chars().take(TEXT_CHARS).collect();
    if out.trim().is_empty() {
        return None;
    }
    let title = x
        .title
        .filter(|t| landing_core::naming::title_fits_text(t, &x.text))
        .or_else(|| landing_core::naming::title_from_text(&x.text));
    Some(Preview::Text { title, text: out.trim_end().to_string() })
}

/// Contenu d'une archive ZIP : le nombre de fichiers et leurs noms.
fn archive_preview(path: &Path) -> Option<Preview> {
    let data = std::fs::read(path).ok()?;
    let zip = landing_core::zip::Zip::open(&data)?;
    let names: Vec<&str> = zip
        .entries
        .iter()
        .map(|e| e.name.as_str())
        .filter(|n| !n.ends_with('/') && !n.starts_with("__MACOSX/") && !n.ends_with(".DS_Store") && !n.ends_with("Thumbs.db"))
        .collect();
    if names.is_empty() {
        return None;
    }
    let fr = crate::lang() == "fr";
    let title = match (names.len(), fr) {
        (1, true) => "Archive : 1 fichier".to_string(),
        (n, true) => format!("Archive : {n} fichiers"),
        (1, false) => "Archive: 1 file".to_string(),
        (n, false) => format!("Archive: {n} files"),
    };
    let mut text: String = names.iter().take(ARCHIVE_NAMES).map(|n| format!("{n}\n")).collect();
    if names.len() > ARCHIVE_NAMES {
        let more = names.len() - ARCHIVE_NAMES;
        text.push_str(&if fr { format!("… et {more} autres") } else { format!("… and {more} more") });
    }
    Some(Preview::Text { title: Some(title), text: text.trim_end().to_string() })
}

fn data_url(mime: &str, bytes: &[u8]) -> String {
    format!("data:{mime};base64,{}", base64(bytes))
}

/// Encodage base64 standard (sans dépendance).
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { ALPHABET[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { ALPHABET[n as usize & 63] as char } else { '=' });
    }
    out
}

#[cfg(windows)]
mod imp {
    use std::path::Path;

    use windows::core::{Interface, HSTRING};
    use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
    use windows::Graphics::Imaging::{
        BitmapAlphaMode, BitmapDecoder, BitmapEncoder, BitmapInterpolationMode, BitmapPixelFormat, BitmapTransform,
        ColorManagementMode, ExifOrientationMode, SoftwareBitmap,
    };
    use windows::Storage::FileProperties::{ThumbnailMode, ThumbnailOptions, ThumbnailType};
    use windows::Storage::Streams::{Buffer, DataReader, IRandomAccessStream, InMemoryRandomAccessStream, InputStreamOptions};
    use windows::Storage::{FileAccessMode, StorageFile};

    type R<T> = windows::core::Result<T>;

    fn open(path: &Path) -> R<StorageFile> {
        StorageFile::GetFileFromPathAsync(&HSTRING::from(&*path.to_string_lossy()))?.join()
    }

    /// Contenu complet d'un flux en mémoire.
    fn bytes_of(stream: &InMemoryRandomAccessStream) -> R<Vec<u8>> {
        let size = stream.Size()? as u32;
        let buffer = Buffer::Create(size)?;
        let filled = stream.GetInputStreamAt(0)?.ReadAsync(&buffer, size, InputStreamOptions::None)?.join()?;
        let mut out = vec![0u8; filled.Length()? as usize];
        DataReader::FromBuffer(&filled)?.ReadBytes(&mut out)?;
        Ok(out)
    }

    /// Image décodée, réduite pour que son plus grand côté ne dépasse pas `max_side`.
    fn decode(stream: &IRandomAccessStream, max_side: u32, alpha: BitmapAlphaMode) -> R<SoftwareBitmap> {
        let decoder = BitmapDecoder::CreateAsync(stream)?.join()?;
        let (w, h) = (decoder.OrientedPixelWidth()?, decoder.OrientedPixelHeight()?);
        let transform = BitmapTransform::new()?;
        let largest = w.max(h).max(1);
        if largest > max_side {
            let scale = max_side as f64 / largest as f64;
            // La transformation s'applique avant l'orientation EXIF : dimensions brutes.
            let (rw, rh) = (decoder.PixelWidth()?, decoder.PixelHeight()?);
            transform.SetScaledWidth(((rw as f64 * scale).round() as u32).max(1))?;
            transform.SetScaledHeight(((rh as f64 * scale).round() as u32).max(1))?;
            transform.SetInterpolationMode(BitmapInterpolationMode::Fant)?;
        }
        decoder
            .GetSoftwareBitmapTransformedAsync(BitmapPixelFormat::Bgra8, alpha, &transform, ExifOrientationMode::RespectExifOrientation, ColorManagementMode::ColorManageToSRgb)?
            .join()
    }

    /// Encode une image en JPEG (photos) ou en PNG (transparence, captures).
    fn encode(bitmap: &SoftwareBitmap, jpeg: bool) -> R<Vec<u8>> {
        let stream = InMemoryRandomAccessStream::new()?;
        let id = if jpeg { BitmapEncoder::JpegEncoderId()? } else { BitmapEncoder::PngEncoderId()? };
        let encoder = BitmapEncoder::CreateAsync(id, &stream.cast::<IRandomAccessStream>()?)?.join()?;
        encoder.SetSoftwareBitmap(bitmap)?;
        encoder.FlushAsync()?.join()?;
        bytes_of(&stream)
    }

    /// Premières pages d'un PDF en JPEG, et le nombre total de pages.
    pub fn pdf_pages(path: &Path, max_pages: u32, width: f64) -> Result<(Vec<Vec<u8>>, u32), String> {
        let run = || -> R<(Vec<Vec<u8>>, u32)> {
            let doc = PdfDocument::LoadFromFileAsync(&open(path)?)?.join()?;
            let total = doc.PageCount()?;
            let mut pages = Vec::new();
            for i in 0..total.min(max_pages) {
                let page = doc.GetPage(i)?;
                let options = PdfPageRenderOptions::new()?;
                options.SetDestinationWidth(width as u32)?;
                options.SetBitmapEncoderId(BitmapEncoder::JpegEncoderId()?)?;
                let stream = InMemoryRandomAccessStream::new()?;
                page.RenderWithOptionsToStreamAsync(&stream, &options)?.join()?;
                pages.push(bytes_of(&stream)?);
            }
            Ok((pages, total))
        };
        run().map_err(|e| e.to_string())
    }

    /// Image réduite : JPEG pour une photo, PNG pour une image qui peut être transparente.
    pub fn image(path: &Path, max_side: u32) -> Result<(&'static str, Vec<u8>), String> {
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let png = matches!(ext.as_str(), "png" | "gif" | "bmp");
        let run = || -> R<Vec<u8>> {
            let stream = open(path)?.OpenAsync(FileAccessMode::Read)?.join()?;
            let alpha = if png { BitmapAlphaMode::Straight } else { BitmapAlphaMode::Ignore };
            encode(&decode(&stream, max_side, alpha)?, !png)
        };
        run().map(|b| (if png { "image/png" } else { "image/jpeg" }, b)).map_err(|e| e.to_string())
    }

    /// Vignette de l'Explorateur (vidéos, documents avec aperçu) ; pas une simple icône.
    pub fn thumbnail(path: &Path) -> Option<(&'static str, Vec<u8>)> {
        let run = || -> R<Option<Vec<u8>>> {
            let thumb = open(path)?.GetThumbnailAsync(ThumbnailMode::SingleItem, 720, ThumbnailOptions::ResizeThumbnail)?.join()?;
            if thumb.Type()? != ThumbnailType::Image {
                return Ok(None);
            }
            let stream: IRandomAccessStream = thumb.cast()?;
            Ok(Some(encode(&decode(&stream, 720, BitmapAlphaMode::Ignore)?, true)?))
        };
        run().ok().flatten().map(|b| ("image/jpeg", b))
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::Path;

    pub fn pdf_pages(_: &Path, _: u32, _: f64) -> Result<(Vec<Vec<u8>>, u32), String> {
        Err("aperçu disponible sous Windows seulement".into())
    }

    pub fn image(_: &Path, _: u32) -> Result<(&'static str, Vec<u8>), String> {
        Err("aperçu disponible sous Windows seulement".into())
    }

    pub fn thumbnail(_: &Path) -> Option<(&'static str, Vec<u8>)> {
        None
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(super::base64(b""), "");
        assert_eq!(super::base64(b"f"), "Zg==");
        assert_eq!(super::base64(b"fo"), "Zm8=");
        assert_eq!(super::base64(b"foo"), "Zm9v");
        assert_eq!(super::base64(b"Landing \xff"), "TGFuZGluZyD/");
    }
}
