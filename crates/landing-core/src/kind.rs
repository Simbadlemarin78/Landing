//! Catégorie d'un fichier d'après son extension.

/// Grande famille d'un fichier. Sert au moteur (dossiers par défaut, affinités)
/// et à l'interface (actions spéciales pour les installeurs et les archives).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileKind {
    Document,
    Spreadsheet,
    Presentation,
    Image,
    Video,
    Audio,
    Archive,
    Installer,
    Ebook,
    Code,
    Font,
    Other,
}

impl FileKind {
    /// Déduit la catégorie d'une extension (sans le point, casse indifférente).
    pub fn from_ext(ext: &str) -> FileKind {
        let e = ext.to_ascii_lowercase();
        match e.as_str() {
            "pdf" | "doc" | "docx" | "odt" | "rtf" | "txt" | "md" | "pages" | "tex" | "xps" | "oxps" => {
                FileKind::Document
            }
            "xls" | "xlsx" | "xlsm" | "xlsb" | "ods" | "csv" | "tsv" | "numbers" => FileKind::Spreadsheet,
            "ppt" | "pptx" | "pps" | "ppsx" | "odp" | "key" => FileKind::Presentation,
            "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "heif" | "bmp" | "tif" | "tiff" | "svg"
            | "avif" | "ico" | "raw" | "cr2" | "nef" | "arw" | "dng" | "psd" | "ai" => FileKind::Image,
            "mp4" | "mov" | "avi" | "mkv" | "webm" | "m4v" | "wmv" | "flv" | "3gp" | "mts" => FileKind::Video,
            "mp3" | "wav" | "flac" | "m4a" | "aac" | "ogg" | "opus" | "wma" | "aiff" | "mid" | "midi" => {
                FileKind::Audio
            }
            "zip" | "rar" | "7z" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "cab" | "iso" => {
                FileKind::Archive
            }
            "exe" | "msi" | "msix" | "msixbundle" | "appx" | "appxbundle" | "dmg" | "pkg" | "deb" | "rpm"
            | "apk" => FileKind::Installer,
            "epub" | "mobi" | "azw" | "azw3" | "djvu" | "cbz" | "cbr" => FileKind::Ebook,
            "json" | "xml" | "yaml" | "yml" | "toml" | "py" | "ipynb" | "js" | "ts" | "html" | "css"
            | "java" | "c" | "cpp" | "h" | "rs" | "go" | "sql" | "sh" | "ps1" | "bat" | "r" | "m" => {
                FileKind::Code
            }
            "ttf" | "otf" | "woff" | "woff2" => FileKind::Font,
            _ => FileKind::Other,
        }
    }

    /// Identifiant stable (pour l'interface et la persistance).
    pub fn id(self) -> &'static str {
        match self {
            FileKind::Document => "document",
            FileKind::Spreadsheet => "spreadsheet",
            FileKind::Presentation => "presentation",
            FileKind::Image => "image",
            FileKind::Video => "video",
            FileKind::Audio => "audio",
            FileKind::Archive => "archive",
            FileKind::Installer => "installer",
            FileKind::Ebook => "ebook",
            FileKind::Code => "code",
            FileKind::Font => "font",
            FileKind::Other => "other",
        }
    }

    /// Nom de dossier proposé quand rien d'existant ne convient (convention française).
    pub fn default_folder_name(self) -> &'static str {
        match self {
            FileKind::Document => "Documents divers",
            FileKind::Spreadsheet => "Tableurs",
            FileKind::Presentation => "Présentations",
            FileKind::Image => "Images",
            FileKind::Video => "Vidéos",
            FileKind::Audio => "Musique",
            FileKind::Archive => "Archives",
            FileKind::Installer => "Installeurs",
            FileKind::Ebook => "Livres",
            FileKind::Code => "Code",
            FileKind::Font => "Polices",
            FileKind::Other => "À trier",
        }
    }

    /// Mots qui, dans un nom de dossier, signalent une affinité avec cette catégorie.
    pub fn affinity_words(self) -> &'static [&'static str] {
        match self {
            FileKind::Image => &["image", "photo", "picture", "capture", "screenshot", "wallpaper", "fond"],
            FileKind::Video => &["video", "film", "movie", "clip", "rush", "montage"],
            FileKind::Audio => &["musique", "music", "audio", "son", "podcast", "enregistrement", "sound"],
            FileKind::Archive => &["archive", "zip", "backup", "sauvegarde"],
            FileKind::Installer => &["installeur", "installer", "setup", "logiciel", "software", "programme"],
            FileKind::Spreadsheet => &["tableur", "excel", "budget", "compta", "comptabilite", "data", "donnee"],
            FileKind::Presentation => &["presentation", "slide", "diapo", "powerpoint", "pitch", "deck"],
            FileKind::Ebook => &["livre", "book", "ebook", "lecture", "bibliotheque", "library"],
            FileKind::Code => &["code", "dev", "projet", "project", "script"],
            FileKind::Font => &["police", "font", "typo"],
            FileKind::Document | FileKind::Other => &[],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_from_ext() {
        assert_eq!(FileKind::from_ext("PDF"), FileKind::Document);
        assert_eq!(FileKind::from_ext("msi"), FileKind::Installer);
        assert_eq!(FileKind::from_ext("heic"), FileKind::Image);
        assert_eq!(FileKind::from_ext("7z"), FileKind::Archive);
        assert_eq!(FileKind::from_ext(""), FileKind::Other);
    }
}
