//! Noms de fichiers : nettoyage et propositions sans IA.
//!
//! Convention (validée produit) : français, le sujet d'abord, la date *du document*
//! quand on la connaît, jamais la date de téléchargement. Les propositions IA
//! (version Pro) viendront compléter ces noms, pas les remplacer : le nom nettoyé
//! est toujours disponible instantanément.

use crate::kind::FileKind;
use crate::text::{capitalize_first, fold, is_noise_chunk, tokens};
use crate::zone::brand_of;

/// Longueur maximale d'un nom proposé (hors extension).
pub const MAX_STEM_CHARS: usize = 120;

/// Sépare un nom de fichier en (racine, extension sans point). Gère les doubles
/// extensions d'archives (`.tar.gz`) et les noms sans extension.
pub fn split_name(file_name: &str) -> (String, String) {
    let lower = file_name.to_lowercase();
    for double in [".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst"] {
        if lower.ends_with(double) && file_name.len() > double.len() {
            let cut = file_name.len() - double.len();
            return (file_name[..cut].to_string(), file_name[cut + 1..].to_string());
        }
    }
    match file_name.rfind('.') {
        Some(i) if i > 0 && i < file_name.len() - 1 => {
            let ext = &file_name[i + 1..];
            // Une « extension » avec espaces ou trop longue n'en est pas une ("Rapport v2.final version").
            if ext.len() <= 10 && !ext.contains(' ') {
                return (file_name[..i].to_string(), ext.to_string());
            }
            (file_name.to_string(), String::new())
        }
        _ => (file_name.to_string(), String::new()),
    }
}

/// Recompose un nom de fichier.
pub fn join_name(stem: &str, ext: &str) -> String {
    if ext.is_empty() {
        stem.to_string()
    } else {
        format!("{stem}.{ext}")
    }
}

/// Décode les séquences `%XX` (noms issus d'URL : `Facture%20EDF.pdf`).
fn percent_decode(s: &str) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    let hex = |b: u8| (b as char).to_digit(16).map(|v| v as u8);
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Encodage d'URL dont les `%` sont devenus des `_` :
/// `Chapitre_203_20_3A_20R_C3_A9visions` → `Chapitre 3 : Révisions`. On ne décode
/// que si les indices sont nets (un espace encodé et un accent ou une ponctuation
/// encodés), pour ne jamais abîmer `rapport_2023_2024`.
fn underscore_decode(s: &str) -> Option<String> {
    let up = s.to_ascii_uppercase();
    let space = up.contains("_20");
    let utf8 = ["_C3_", "_C2_", "_C5_", "_E2_"].iter().any(|p| up.contains(p));
    let punct = ["_27", "_3A", "_2C", "_28", "_29", "_26", "_2B"].iter().any(|p| up.contains(p));
    if !(space && (utf8 || punct)) {
        return None;
    }
    let bytes = s.as_bytes();
    let mut with_percent = String::with_capacity(s.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex2 = i + 2 < bytes.len() && bytes[i + 1].is_ascii_hexdigit() && bytes[i + 2].is_ascii_hexdigit();
        if bytes[i] == b'_' && hex2 {
            with_percent.push('%');
        } else {
            with_percent.push(bytes[i] as char);
        }
        i += 1;
    }
    let decoded = percent_decode(&with_percent);
    (!decoded.contains('\u{FFFD}')).then_some(decoded)
}

/// Retire les marqueurs de doublon et de copie : `(1)`, ` - Copie`, `Copy of`…
fn strip_copy_markers(s: &str) -> String {
    let mut t = s.trim().to_string();
    loop {
        let before = t.clone();
        // " (12)" ou "(12)" en fin
        if t.ends_with(')') {
            if let Some(open) = t.rfind('(') {
                let inner = &t[open + 1..t.len() - 1];
                if !inner.is_empty() && inner.len() <= 3 && inner.chars().all(|c| c.is_ascii_digit()) {
                    t.truncate(open);
                    t = t.trim_end().to_string();
                }
            }
        }
        let lower = fold(&t);
        for suffix in [" - copie", " - copy", "_copie", "_copy", " copie", " copy"] {
            if lower.ends_with(suffix) {
                let keep = t.chars().count() - suffix.chars().count();
                t = t.chars().take(keep).collect::<String>().trim_end().to_string();
                break;
            }
        }
        let lower = fold(&t);
        for prefix in ["copie de ", "copy of "] {
            if lower.starts_with(prefix) {
                t = t.chars().skip(prefix.chars().count()).collect::<String>().trim_start().to_string();
                break;
            }
        }
        if t == before {
            break;
        }
    }
    t
}

/// Date calendaire simple.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Date {
    pub y: u16,
    pub m: u8,
    pub d: u8,
}

impl Date {
    pub fn new(y: u16, m: u8, d: u8) -> Option<Date> {
        let dim = match m {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
            2 => 28,
            _ => return None,
        };
        if (1950..=2099).contains(&y) && d >= 1 && d <= dim {
            Some(Date { y, m, d })
        } else {
            None
        }
    }

    pub fn iso(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.y, self.m, self.d)
    }

    /// `"20240311"` → 2024-03-11
    pub fn from_compact(s: &str) -> Option<Date> {
        if s.len() != 8 || !s.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        Date::new(s[0..4].parse().ok()?, s[4..6].parse().ok()?, s[6..8].parse().ok()?)
    }
}

/// Heure (heures, minutes) depuis `"142233"` ou `"1422"`.
fn time_from_compact(s: &str) -> Option<(u8, u8)> {
    // HHMMSS, HHMM, ou HHMMSSmmm (Pixel)
    if !matches!(s.len(), 4 | 6 | 9) || !s.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let h: u8 = s[0..2].parse().ok()?;
    let m: u8 = s[2..4].parse().ok()?;
    (h < 24 && m < 60).then_some((h, m))
}

/// Reconnaît les noms automatiques d'appareils photo, de captures d'écran et de
/// WhatsApp, et les réécrit lisiblement : `IMG_20240311_142233` → `Photo 2024-03-11 14h22`.
fn rewrite_device_name(stem: &str, kind: FileKind) -> Option<String> {
    let parts: Vec<String> = stem
        .split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '’')
        .filter(|p| !p.is_empty())
        .map(|p| p.to_string())
        .collect();
    if parts.is_empty() {
        return None;
    }
    let folded: Vec<String> = parts.iter().map(|p| fold(p)).collect();

    // 1. Libellé d'après les premiers mots.
    let joined = folded.join(" ");
    let is_whatsapp = joined.contains("whatsapp") || folded.iter().any(|p| p.starts_with("wa") && p.len() == 6 && p[2..].chars().all(|c| c.is_ascii_digit()));
    let is_screenshot = joined.starts_with("screenshot")
        || joined.starts_with("screen shot")
        || joined.starts_with("capture d'ecran")
        || joined.starts_with("capture d ecran")
        || joined.starts_with("capture")
        || joined.starts_with("screen");
    let camera_prefix = matches!(
        folded[0].as_str(),
        "img" | "vid" | "pxl" | "mvimg" | "dsc" | "dscn" | "dcim" | "photo" | "video" | "mov" | "picture" | "pic"
    ) || (folded[0].len() > 3 && folded[0].starts_with("img") && folded[0][3..].chars().all(|c| c.is_ascii_digit()));

    if !(is_whatsapp || is_screenshot || camera_prefix) {
        return None;
    }

    // 2. Date et heure, sous forme compacte ou découpée.
    let mut date: Option<Date> = None;
    let mut time: Option<(u8, u8)> = None;
    let mut i = 0;
    while i < folded.len() {
        let p = folded[i].as_str();
        // "img20240311" collé au préfixe
        let digits_tail: String = p.chars().skip_while(|c| !c.is_ascii_digit()).collect();
        if date.is_none() {
            if let Some(d) = Date::from_compact(&digits_tail) {
                date = Some(d);
                i += 1;
                continue;
            }
            if p.len() == 4 && i + 2 < folded.len() {
                if let (Ok(y), Ok(m), Ok(d)) = (p.parse(), folded[i + 1].parse(), folded[i + 2].parse()) {
                    if folded[i + 1].len() <= 2 && folded[i + 2].len() <= 2 {
                        if let Some(dt) = Date::new(y, m, d) {
                            date = Some(dt);
                            i += 3;
                            continue;
                        }
                    }
                }
            }
        } else if time.is_none() {
            // L'heure est un bloc purement numérique (pas « WA0001 » de WhatsApp).
            if let Some(t) = time_from_compact(p) {
                time = Some(t);
            } else if i + 1 < folded.len() {
                if let (Ok(h), Ok(m)) = (p.parse::<u8>(), folded[i + 1].parse::<u8>()) {
                    if p.len() <= 2 && folded[i + 1].len() == 2 && h < 24 && m < 60 {
                        time = Some((h, m));
                    }
                }
            }
        }
        i += 1;
    }
    let date = date?;

    let label = if is_screenshot {
        "Capture d'écran".to_string()
    } else {
        let base = match kind {
            FileKind::Video => "Vidéo",
            FileKind::Image => "Photo",
            FileKind::Audio => "Audio",
            _ if folded.iter().any(|p| p == "scan") => "Scan",
            _ => "Document",
        };
        if is_whatsapp {
            format!("{base} WhatsApp")
        } else {
            base.to_string()
        }
    };
    let mut out = format!("{label} {}", date.iso());
    if let Some((h, m)) = time {
        out.push_str(&format!(" {h:02}h{m:02}"));
    }
    Some(out)
}

/// Grandes villes (gares, billets) : elles gardent leur majuscule dans un nom remis en casse.
const CITIES: &[&str] = &[
    "paris", "lyon", "marseille", "toulouse", "nice", "nantes", "strasbourg", "montpellier", "bordeaux", "lille",
    "rennes", "reims", "toulon", "grenoble", "dijon", "angers", "nimes", "brest", "tours", "amiens", "limoges",
    "annecy", "perpignan", "metz", "besancon", "orleans", "rouen", "caen", "nancy", "avignon", "cannes", "antibes",
    "versailles", "palaiseau", "london", "londres", "bruxelles", "geneve", "lausanne", "barcelone", "madrid", "rome",
    "milan", "berlin", "munich", "amsterdam", "new", "york",
];

/// Mots courts gardés en minuscules lors de la remise en casse d'un nom TOUT EN MAJUSCULES.
const LOWER_SMALL_WORDS: &[&str] = &[
    "de", "du", "des", "la", "le", "les", "et", "en", "au", "aux", "un", "une", "a", "l", "d", "of",
    "the", "and", "to", "for", "in", "on", "ans", "an", "par", "sur", "pour", "sans", "avec", "est", "son",
    "sa", "ses", "mon", "ma", "mes", "ton", "ta", "tes", "nos", "vos", "qui", "que", "ou", "not", "but", "all",
    "new", "key", "our", "you", "its", "was", "are", "can", "how", "why", "who", "top", "art", "law", "war",
];

/// Sigle probable (`DM`, `EDF`, `MP`, `PSI`) dans un nom tout en majuscules : court et
/// presque sans voyelle. `KEY`, `ANS`, `TITRE` sont des mots.
fn looks_like_acronym(part: &str) -> bool {
    // Référence ou code (`K7QZPX`, `17H08`, `DS4`) : intouchable.
    if part.chars().any(|c| c.is_ascii_digit()) {
        return true;
    }
    // Entre parenthèses (`(XEULCR)`), c'est un code d'épreuve.
    if part.starts_with('(') && part.ends_with(')') && part.chars().count() <= 8 {
        return true;
    }
    let letters: Vec<char> = part.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.len() <= 2 {
        return true;
    }
    // Sans aucune voyelle (`SSZMZH`, `CNC`), ce n'est pas un mot.
    if letters.len() <= 8 && !letters.iter().any(|c| "AEIOUYÀÂÄÉÈÊËÎÏÔÖÙÛÜaeiouy".contains(*c)) {
        return true;
    }
    let vowels = letters.iter().filter(|c| "aeiouyAEIOUYÀÂÄÉÈÊËÎÏÔÖÙÛÜ".contains(**c)).count();
    (letters.len() <= 3 && vowels <= 1) || (letters.len() <= 5 && vowels == 0)
}

/// `TITRE DU RAPPORT DE STAGE` → `Titre du rapport de stage` ; `DM ANGLAIS VF` → `DM anglais VF` ;
/// `2023 MP-MPI-PC RAPPORT ORAL` → `2023 MP-MPI-PC rapport oral`.
fn unshout(s: &str) -> String {
    let letters: Vec<char> = s.chars().filter(|c| c.is_alphabetic()).collect();
    let all_upper = !letters.is_empty() && letters.iter().all(|c| c.is_uppercase());
    let long_words = s.split_whitespace().filter(|w| w.chars().filter(|c| c.is_alphabetic()).count() >= 4).count();
    if !all_upper || long_words == 0 || s.split_whitespace().count() < 2 {
        return s.to_string();
    }
    let raw: Vec<&str> = s.split(' ').collect();
    // Prénoms et villes connus gardent leur majuscule, et le nom de famille collé au prénom aussi.
    let proper = |w: &str| {
        let f = fold(w.trim_matches(|c: char| !c.is_alphabetic()));
        FIRST_NAMES.contains(&f.as_str()) || CITIES.contains(&f.as_str())
    };
    let words: Vec<String> = raw
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let lw = w.to_lowercase();
            let bare = fold(&lw);
            let bare = bare.trim_matches(|c: char| !c.is_alphanumeric());
            if LOWER_SMALL_WORDS.contains(&bare) {
                return lw;
            }
            let near_first_name = |j: Option<usize>| {
                j.and_then(|j| raw.get(j)).map(|n| FIRST_NAMES.contains(&fold(n).as_str())).unwrap_or(false)
            };
            let has_vowel = fold(w).chars().any(|c| "aeiouy".contains(c));
            if proper(w) || ((near_first_name(i.checked_sub(1)) || near_first_name(Some(i + 1))) && w.chars().all(|c| c.is_alphabetic()) && w.chars().count() >= 3 && has_vowel) {
                return w.split('-').map(|p| capitalize_first(&p.to_lowercase())).collect::<Vec<_>>().join("-");
            }
            // Mot composé : chaque partie garde ses majuscules si c'est un sigle (`MP-PC`).
            w.split('-')
                .map(|p| {
                    if looks_like_acronym(p) {
                        p.to_string()
                    } else if proper(p) {
                        capitalize_first(&p.to_lowercase())
                    } else {
                        p.to_lowercase()
                    }
                })
                .collect::<Vec<_>>()
                .join("-")
        })
        .collect();
    capitalize_first(&words.join(" "))
}

/// Réécrit les dates compactes `20261001` en `2026-10-01` dans un texte.
fn expand_compact_dates(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() && (i == 0 || !chars[i - 1].is_ascii_digit()) {
            let mut j = i;
            while j < chars.len() && chars[j].is_ascii_digit() {
                j += 1;
            }
            let run: String = chars[i..j].iter().collect();
            if let Some(d) = Date::from_compact(&run) {
                if out.chars().last().map(|c| c.is_alphabetic()).unwrap_or(false) {
                    out.push(' ');
                }
                out.push_str(&d.iso());
                // « 19930315rioulthese » → « 1993-03-15 rioulthese »
                if chars.get(j).map(|c| c.is_alphabetic()).unwrap_or(false) {
                    out.push(' ');
                }
            } else {
                out.push_str(&run);
            }
            i = j;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Rend un nom valide sous Windows (et ailleurs) : caractères interdits, noms réservés,
/// espaces et points finaux, longueur.
pub fn sanitize_component(s: &str) -> String {
    let mut out: String = s
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => ' ',
            // Caractères de contrôle (y compris C1, U+0080–U+009F) et invisibles.
            c if c.is_control() || matches!(c, '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}' | '\u{FFFD}') => ' ',
            c => c,
        })
        .collect();
    out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    out = out.trim_end_matches(['.', ' ']).trim_start().to_string();
    if out.chars().count() > MAX_STEM_CHARS {
        let cut: String = out.chars().take(MAX_STEM_CHARS).collect();
        out = match cut.rfind(' ') {
            Some(i) if i > MAX_STEM_CHARS / 2 => cut[..i].to_string(),
            _ => cut,
        };
        out = out.trim_end_matches(['.', ' ', '-']).to_string();
    }
    let upper = out.to_ascii_uppercase();
    let base = upper.split('.').next().unwrap_or("");
    let reserved = matches!(base, "CON" | "PRN" | "AUX" | "NUL")
        || ((base.starts_with("COM") || base.starts_with("LPT"))
            && base.len() == 4
            && base.as_bytes()[3].is_ascii_digit());
    if reserved {
        out.push('_');
    }
    out
}

/// Identifiant de site de partage en tête (`184869437-Electromagnetisme-MP`,
/// `624901715-1001-Questions`) : retiré s'il reste des mots après.
fn strip_id_prefix(s: &str) -> String {
    let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    let rest = &s[digits.len()..];
    let sep = rest.chars().next();
    let rest_letters = rest.chars().filter(|c| c.is_alphabetic()).count();
    if (6..=10).contains(&digits.len()) && matches!(sep, Some('-' | '_' | ' ')) && Date::from_compact(&digits).is_none() && rest_letters >= 4 {
        rest[1..].trim_start_matches(['-', '_', ' ']).to_string()
    } else {
        s.to_string()
    }
}

/// Mentions de téléchargement en fin de nom : `PDF`, `compressed`, `(Z-Library)`, `Z-lib.org`.
fn strip_junk_suffix(s: &str) -> String {
    let mut t = s.trim().to_string();
    loop {
        let low = fold(&t);
        let mut cut = None;
        for junk in [" (z-library)", " z-library", " z library", " z-lib org", " z lib org", " z-lib", " libgen lc", " libgen li", " libgen", " pdf fr", " pdf", " compressed", " compress", " compresse"] {
            if low.ends_with(junk) && t.chars().count() > junk.chars().count() + 3 {
                cut = Some(t.chars().count() - junk.chars().count());
                break;
            }
        }
        match cut {
            Some(n) => t = t.chars().take(n).collect::<String>().trim_end().to_string(),
            None => return t,
        }
    }
}

/// Noms passés par des entités HTML (`l39insoutenable-leacutegegravereteacute`) :
/// `l'insoutenable légèreté`. On ne touche à rien sans entité nommée nette.
fn entity_slug_decode(s: &str) -> String {
    const ENTITIES: &[(&str, &str)] = &[
        ("eacute", "é"), ("egrave", "è"), ("ecirc", "ê"), ("euml", "ë"), ("agrave", "à"), ("acirc", "â"), ("ccedil", "ç"),
        ("ocirc", "ô"), ("icirc", "î"), ("iuml", "ï"), ("ucirc", "û"), ("ugrave", "ù"), ("rsquo", "'"),
    ];
    if !ENTITIES.iter().any(|(e, _)| s.contains(e)) {
        return s.to_string();
    }
    let mut out = s.to_string();
    for (e, c) in ENTITIES {
        out = out.replace(e, c);
    }
    // « l39 », « d39 », « qu39 » : apostrophe codée &#39;
    for p in ["l", "d", "j", "n", "s", "c", "m", "t", "qu", "L", "D"] {
        out = out.replace(&format!("{p}39"), &format!("{p}'"));
    }
    out
}

/// Nettoie la racine d'un nom de fichier, sans rien inventer.
pub fn clean_stem(stem: &str, kind: FileKind) -> String {
    let composed = crate::text::compose(stem);
    let decoded = underscore_decode(&composed).unwrap_or_else(|| percent_decode(&composed));
    let decoded = entity_slug_decode(&decoded);
    let stripped = strip_id_prefix(&strip_copy_markers(&decoded));

    if let Some(device) = rewrite_device_name(&stripped, kind) {
        return sanitize_component(&device);
    }

    // Tirets séparateurs de mots si le nom n'a pas d'espaces et que les tirets dominent
    // les soulignés (`Physique-en-PCPC-Le-Cours_compressed`), pas dans `Banque_X-ÉNS_2011`.
    let hyphens_separate = !stripped.contains(' ') && (stripped.matches('-').count() > stripped.matches('_').count() || !stripped.contains('_'));
    let mut s = stripped.replace('_', " ");
    if !s.contains(' ') && s.matches('+').count() >= 1 {
        s = s.replace('+', " ");
    }
    // Points et tirets utilisés comme séparateurs de mots (mais pas entre chiffres).
    let has_spaces = !hyphens_separate;
    let chars: Vec<char> = s.chars().collect();
    let mut rebuilt = String::with_capacity(s.len());
    for (i, &c) in chars.iter().enumerate() {
        let prev_digit = i > 0 && chars[i - 1].is_ascii_digit();
        let next_digit = chars.get(i + 1).map(|n| n.is_ascii_digit()).unwrap_or(false);
        let between_digits = prev_digit && next_digit;
        match c {
            '.' if !between_digits => rebuilt.push(' '),
            '-' if !has_spaces && !between_digits => rebuilt.push(' '),
            _ => rebuilt.push(c),
        }
    }
    let s = expand_compact_dates(&rebuilt);

    // Retire les identifiants techniques (hash, horodatages, UUID), y compris collés par
    // des points ou des tirets (`5b0694dad0ab13.4763728315271579788547`).
    let noise_word = |w: &str| {
        let chunks: Vec<&str> = w.split(|c: char| !c.is_alphanumeric()).filter(|c| !c.is_empty()).collect();
        let uuid_part = |c: &str| c.len() >= 4 && c.chars().all(|ch| ch.is_ascii_hexdigit()) && c.chars().any(|ch| ch.is_ascii_digit()) && c.chars().any(|ch| ch.is_ascii_alphabetic());
        !chunks.is_empty()
            && chunks.iter().any(|c| is_noise_chunk(c))
            && chunks.iter().all(|c| is_noise_chunk(c) || uuid_part(c) || (c.chars().all(|ch| ch.is_ascii_digit()) && c.len() >= 4))
    };
    let kept: Vec<&str> = s.split(' ').filter(|w| !w.is_empty() && !noise_word(w)).collect();
    let mut s = strip_junk_suffix(&kept.join(" "));
    s = s.trim_matches(|c: char| c == '-' || c == ' ' || c == '.').to_string();
    while s.contains("- -") {
        s = s.replace("- -", "-");
    }

    let s = unshout(&s);
    let s = if s.chars().next().map(|c| c.is_lowercase()).unwrap_or(false) {
        capitalize_first(&s)
    } else {
        s
    };
    let s = sanitize_component(&s);
    if s.is_empty() {
        sanitize_component(stem)
    } else {
        s
    }
}

/// Mots qui, seuls, ne disent rien du contenu.
const GENERIC_WORDS: &[&str] = &[
    "document", "documents", "fichier", "file", "files", "download", "downloads", "image", "images",
    "photo", "scan", "scanned", "numerisation", "untitled", "titre", "sans", "piece", "jointe",
    "attachment", "attachments", "export", "print", "impression", "sheet", "feuille", "new", "nouveau",
    "data", "output", "result", "resultat", "report", "temp", "test", "blob", "default", "index",
    "readme", "lisezmoi",
];

/// Mot qui, seul, ne dit rien du contenu (`document`, `scan`, `export`…).
pub fn is_generic_word(token: &str) -> bool {
    GENERIC_WORDS.contains(&token)
}

/// Même chose pour une racine de mot (`readm` pour `README`).
pub fn is_generic_word_stem(st: &str) -> bool {
    GENERIC_WORDS.iter().any(|w| crate::text::stem(w) == st)
}

/// Vrai si le nom ne contient aucun mot porteur de sens (`document.pdf`, `scan_0042`, `1696943023.pdf`).
pub fn is_generic_stem(stem: &str) -> bool {
    let toks = tokens(stem);
    toks.iter().all(|t| GENERIC_WORDS.contains(&t.as_str()) || t.chars().all(|c| c.is_ascii_digit()))
}

/// Mot tapé au hasard (`fejbchdshj`, `dhjsbcxhj`) : peu de voyelles et une longue
/// suite de consonnes.
pub fn is_gibberish_word(word: &str) -> bool {
    let w = fold(word);
    let letters: Vec<char> = w.chars().filter(|c| c.is_ascii_alphabetic()).collect();
    if letters.len() != w.chars().count() || letters.len() < 3 {
        return false;
    }
    let vowels = letters.iter().filter(|c| "aeiouy".contains(**c)).count();
    // Court et sans voyelle (« hjbb ») : tapé au hasard, sauf sigle en majuscules (SNCF, HTML).
    if vowels == 0 && letters.len() >= 4 && word.chars().any(|c| c.is_lowercase()) {
        return true;
    }
    if letters.len() < 5 {
        return false;
    }
    let mut run = 0;
    let mut max_run = 0;
    for c in &letters {
        if "aeiouy".contains(*c) {
            run = 0;
        } else {
            run += 1;
            max_run = max_run.max(run);
        }
    }
    vowels == 0 || ((vowels as f32) / (letters.len() as f32) < 0.2 && max_run >= 5)
}

/// Nom qui ne dit rien du contenu : générique, tapé au hasard, identifiant technique,
/// ou seulement l'appareil et la date (`WhatsApp Image 2026-10-05 at 17.58.12`).
pub fn is_meaningless_stem(stem: &str) -> bool {
    if is_generic_stem(stem) {
        return true;
    }
    // Mots porteurs de lettres, hors lettres isolées (« d » de « d'écran »).
    let words: Vec<String> = crate::text::split_words(stem)
        .into_iter()
        .filter(|w| w.chars().filter(|c| c.is_alphabetic()).count() >= 2)
        .collect();
    !words.is_empty()
        && words.iter().all(|w| {
            let f = fold(w);
            is_gibberish_word(w) || GENERIC_WORDS.contains(&f.as_str()) || crate::text::is_device_word(w) || crate::text::is_stopword(&f)
        })
}

/// Début de ligne qui n'introduit pas un titre (formules, mentions, adresses,
/// signatures, consignes, messages de logiciels).
const NOT_A_TITLE: &[&str] = &[
    "page ", "this is", "dear ", "bonjour", "madame", "monsieur", "objet", "ref ", "réf", "date", "tel", "tél",
    "http", "www", "copyright", "©", "imprim", "print", "généré", "generated", "voucher", "invoice no", "n°",
    "version", "draft", "brouillon", "confidentiel", "confidential", "sommaire", "table des matières", "contents",
    "name", "surname", "first name", "last name", "nom :", "nom et prénom", "prénom", "email", "e-mail", "mail :",
    "phone", "téléphone", "address", "adresse", "by ", "par ", "auteur", "author", "credit", "crédit", "photo :",
    "source", "powered by", "please wait", "see profile", "for further", "if this message", "loading",
    "tournez la page", "t.s.v.p", "s.v.p", "ceci est", "valable", "numéro", "numero", "reference", "référence",
    "professeur", "prof.", "lieutenant", "colonel", "capitaine", "commandant", "général ", "l'ingénieur",
    "l’ingénieur", "docteur", "dr ", "mme ", "m. ", "mr ", "mrs ", "ms ", "cher ", "chère ", "hello", "salut",
    "merci", "durée", "duree", "duration", "cordialement", "best regards", "amitiés", "bisous", "summarize", "answer the", "read the",
];

/// Premiers mots d'un en-tête d'établissement (« Lycée Victor-Hugo », « École polytechnique ») :
/// il revient sur tous les documents de l'école, il ne dit pas lequel c'est.
const INSTITUTION_HEADS: &[&str] = &[
    "lycee", "ecole", "ecoles", "universite", "universites", "university", "institut", "institute", "laboratoire",
    "academie", "ministere", "faculte", "departement", "prefecture", "mairie", "rectorat", "ens", "ensta", "hec",
    "polytechnique", "sorbonne", "classe", "classes", "filiere", "filieres", "campus", "service", "direction",
];

/// Mots qui disent la nature d'un document : un titre qui en contient un est rarement un en-tête.
const DOC_TYPE_WORDS: &[&str] = &[
    "rapport", "compte", "rendu", "corrige", "correction", "enonce", "sujet", "devoir", "examen", "epreuve",
    "composition", "cours", "td", "tp", "exercices", "fiche", "synthese", "resume", "memoire", "these",
    "attestation", "certificat", "facture", "contrat", "convention", "releve", "bulletin", "planning",
    "programme", "reglement", "convocation", "billet", "recu", "avis", "notice", "guide", "manuel",
    "questionnaire", "formulaire", "dossier", "lettre", "proces", "dm", "ds", "annales",
    "concours", "admission", "admissibilite", "resultats", "classement", "colle", "colles", "oraux", "oral",
    "polycopie", "chapitre", "lecon", "cv", "curriculum", "report", "exam", "homework", "lecture", "syllabus",
    "invoice", "contract", "statement", "ticket", "booking", "itinerary", "certificate", "application",
];

/// Premiers mots d'un intertitre (« Partie I », « Exercice 2 », « Notations ») :
/// le document commence par là, mais ce n'est pas son titre.
const SECTION_WORDS: &[&str] = &[
    "partie", "section", "exercice", "exercise", "question", "questions", "annexe", "appendix", "document",
    "introduction", "conclusion", "notations", "notation", "preambule", "prerequis", "preface", "avant",
    "remerciements", "acknowledgements", "abstract", "debut", "fin", "premiere", "deuxieme", "seconde",
    "troisieme", "part", "chapter",
];

/// Voies d'une adresse (« 16 avenue d'Aligre », « Boulevard des Maréchaux »).
const STREET_WORDS: &[&str] = &["rue", "avenue", "av", "boulevard", "bd", "chemin", "allee", "impasse", "quai", "route", "square", "voie"];

/// Prénoms courants (français et anglais) : une ligne faite d'un prénom et de noms
/// propres est une signature ou un auteur, pas un titre.
const FIRST_NAMES: &[&str] = &[
    "adam", "adrien", "agathe", "alain", "alexandre", "alexis", "alice", "alicia", "aline", "amandine", "ambroise",
    "amelie", "anais", "andre", "anne", "antoine", "arnaud", "arthur", "audrey", "aurelien", "axel", "baptiste",
    "benjamin", "benoit", "bernard", "bertrand", "camille", "caroline", "catherine", "cecile", "celine", "charles",
    "charlotte", "chloe", "christian", "christine", "christophe", "claire", "claude", "clement", "constance",
    "corinne", "cyril", "damien", "daniel", "david", "denis", "didier", "dominique", "elisabeth", "eloise", "emile",
    "emilie", "emma", "emmanuel", "emmanuelle", "eric", "etienne", "eva", "fabien", "fabrice", "florence", "florian",
    "francois", "francoise", "frederic", "gabriel", "gaspard", "gerard", "gilles", "guillaume", "helene", "henri",
    "herve", "hubert", "hugo", "ines", "isabelle", "jacques", "jean", "jeanne", "jerome", "joseph", "jules",
    "julia", "julie", "julien", "juliette", "justine", "karim", "laura", "laure", "laurent", "lea", "leo", "leon",
    "lisa", "louis", "louise", "luc", "lucas", "lucie", "manon", "marc", "margaux", "marie", "marine", "mathieu",
    "mathilde", "matthieu", "maxime", "michel", "mohamed", "mustapha", "nathalie", "nicolas", "noe", "olivier",
    "pascal", "patrick", "paul", "pauline", "philippe", "pierre", "quentin", "raphael", "remi", "robert",
    "romain", "sacha", "samuel", "sandrine", "sarah", "sebastien", "serge", "simon", "solal", "sophie",
    "stephane", "sylvie", "theo", "thibault", "thierry", "thomas", "tristan", "valentin", "valerie", "victor",
    "vincent", "violette", "virginie", "xavier", "yann", "yves", "zacharie", "zoe", "james", "john", "robert",
    "michael", "william", "richard", "mark", "george", "edward", "peter", "anna", "mary", "elizabeth", "sarah",
    "emily", "jennifer", "susan", "steven", "andrew", "kevin", "brian", "jason", "matthew", "ryan", "eric",
];

/// Ponctuation tolérée seule entre deux parties d'un titre (« Rapport – 2024 »).
fn is_title_separator(tok: &str) -> bool {
    matches!(tok, "-" | "–" | "—" | "―" | "⏤" | "&" | "+" | "/" | ":" | "|" | "·" | "…")
}

/// Forme d'un morceau de mot, en suites de majuscules (U), minuscules (L), chiffres (D).
fn shape(piece: &str) -> Vec<(char, usize)> {
    let mut runs: Vec<(char, usize)> = Vec::new();
    for c in piece.chars() {
        let k = if c.is_ascii_digit() {
            'D'
        } else if c.is_uppercase() {
            'U'
        } else if c.is_lowercase() {
            'L'
        } else {
            '?'
        };
        match runs.last_mut() {
            Some((last, n)) if *last == k => *n += 1,
            _ => runs.push((k, 1)),
        }
    }
    runs
}

/// Morceau de mot à la forme plausible : `Rapport`, `EDF`, `TD3`, `1er`, `PowerPoint`,
/// `iPhone`, `ChatGPT`, `TDs` ; pas `2MXvDEF`, `ocssA`, `pADC`.
fn plausible_piece(piece: &str) -> bool {
    let runs = shape(piece);
    let kinds: String = runs.iter().map(|(k, _)| *k).collect();
    if kinds.contains('?') {
        return false;
    }
    let ok = match kinds.as_str() {
        "" | "L" | "U" | "UL" | "D" | "DL" | "DU" | "UD" | "LD" | "ULD" => true,
        // CamelCase : PowerPoint, LinkedIn, McKinsey
        "ULUL" => runs[1].1 >= 2 && runs[3].1 >= 2,
        // iPhone, eBay
        "LUL" => runs[0].1 == 1 && runs[2].1 >= 2,
        // iOS, macOS
        "LU" => runs[1].1 == 2 && runs[0].1 <= 3,
        // ChatGPT
        "ULU" => runs[0].1 == 1 && runs[1].1 >= 2 && runs[2].1 >= 2,
        _ => false,
    };
    // Minuscules sans voyelle (`crc`, `spplns`) : débris, pas un mot.
    let vowelless = kinds == "L" && piece.chars().count() >= 3 && !fold(piece).chars().any(|c| "aeiouy".contains(c));
    ok && !vowelless && !(kinds == "L" && is_gibberish_word(piece))
}

/// Mot d'un titre qui a l'air d'un vrai mot (ou d'un nombre, d'un sigle, d'un code de
/// cours), pas d'un débris de reconnaissance de texte (`2MXvDEF,ocssA'`, `n•`).
fn is_clean_title_word(raw: &str) -> bool {
    if is_title_separator(raw) {
        return true;
    }
    let w = raw
        .trim_start_matches(['"', '«', '“', '‘', '\'', '(', '[', '¿', '¡'])
        .trim_end_matches(['"', '»', '”', '’', '\'', '.', ',', ';', ':', '!', '?', ')', ']', '…', '*', '∗', '%']);
    if w.is_empty() {
        return is_title_separator(raw);
    }
    const JOINERS: &str = "'’”“-./°&+_()";
    if !w.chars().all(|c| c.is_alphanumeric() || JOINERS.contains(c)) {
        return false;
    }
    w.split(|c: char| JOINERS.contains(c)).all(plausible_piece)
}

/// Lettres d'un mot (accents compris).
fn letter_count(w: &str) -> usize {
    w.chars().filter(|c| c.is_alphabetic()).count()
}

/// Mot en minuscules sans accents ni ponctuation autour.
fn bare(w: &str) -> String {
    fold(w.trim_matches(|c: char| !c.is_alphanumeric()))
}

/// La ligne ressemble-t-elle à du texte lisible ? Écarte les débris de reconnaissance
/// de texte (`Circulaire n• 2MXvDEF,ocssA'`, `Ni NON`, `T aouf iki said`) et les lignes
/// techniques (LaTeX, CSV, caractères privés de police).
pub fn is_plausible_title(line: &str) -> bool {
    if line.chars().any(|c| matches!(c, '\u{E000}'..='\u{F8FF}' | '\u{FFFD}' | '\\' | '{' | '}' | '=' | '@' | '~' | '^' | '•' | '■' | '□' | '▪' | '●')) {
        return false;
    }
    // Valeurs séparées par des virgules (`ID,Project Name,Status`) : un tableau, pas un titre.
    if line.matches(',').count() >= 2 && line.split(',').skip(1).filter(|p| !p.starts_with(' ')).count() >= 2 {
        return false;
    }
    let toks: Vec<&str> = line.split_whitespace().collect();
    if toks.is_empty() {
        return false;
    }
    let weird = toks.iter().filter(|t| !is_clean_title_word(t)).count();
    if weird > 0 && (toks.len() <= 8 || weird * 6 > toks.len()) {
        return false;
    }
    // Lettre isolée suivie d'un mot en minuscules : capitale décrochée (`C orrigé`, `U niversité`).
    for pair in toks.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let single_cap = a.chars().count() == 1 && a.chars().all(|c| c.is_uppercase()) && !matches!(a, "A" | "À" | "Y");
        if single_cap && b.chars().next().map(|c| c.is_lowercase()).unwrap_or(false) {
            return false;
        }
    }
    // Lettre minuscule isolée au milieu (`Corrig e pour`) : mot coupé.
    if toks.iter().skip(1).any(|t| t.chars().count() == 1 && t.chars().all(|c| c.is_lowercase()) && !matches!(*t, "a" | "à" | "y" | "o" | "ô")) {
        return false;
    }
    let wordy: Vec<&str> = toks.iter().copied().filter(|t| letter_count(t) > 0).collect();
    if wordy.is_empty() {
        return false;
    }
    let long = wordy.iter().filter(|t| letter_count(t) >= 4 && !crate::text::is_stopword(&bare(t))).count();
    // Que des sigles (`CCP MP`, `E3A MP`) : court mais lisible.
    let acronyms = wordy.len() >= 2 && wordy.len() <= 4 && wordy.iter().all(|t| {
        let b = t.trim_matches(|c: char| !c.is_alphanumeric());
        b.chars().count() <= 5 && b.chars().all(|c| c.is_uppercase() || c.is_ascii_digit()) && b.chars().any(|c| c.is_uppercase())
    });
    if long == 0 && !acronyms {
        return false;
    }
    true
}

/// « Lycée Victor-Hugo », « École polytechnique – écoles normales supérieures » : l'en-tête
/// de l'établissement, pas le titre du document.
fn is_institution_line(words: &[String]) -> bool {
    words.first().map(|w| INSTITUTION_HEADS.contains(&w.as_str())).unwrap_or(false) && !words.iter().any(|w| DOC_TYPE_WORDS.contains(&w.as_str()))
}

/// « Pascal Olive », « Hubert Coste, Tristan Nerson », « DUPONT Arthur » : des personnes
/// (auteurs, signataires), pas un titre.
fn is_person_line(line: &str, words: &[String]) -> bool {
    let toks: Vec<&str> = line
        .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
        .map(|t| t.trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '\''))
        .filter(|t| !t.is_empty())
        .collect();
    if toks.is_empty() || toks.len() > 9 || words.iter().any(|w| DOC_TYPE_WORDS.contains(&w.as_str())) {
        return false;
    }
    let particles = ["de", "du", "des", "le", "la", "van", "von", "et", "and", "&", "d'"];
    let mut first_name = false;
    for (i, t) in toks.iter().enumerate() {
        let f = fold(t);
        if particles.contains(&f.as_str()) {
            continue;
        }
        if !t.chars().all(|c| c.is_alphabetic() || c == '-' || c == '\'') {
            return false;
        }
        if t.split('-').any(|p| FIRST_NAMES.contains(&fold(p).as_str())) {
            first_name = true;
        }
        // Nom propre : majuscule initiale ; un nom de famille en minuscules n'est toléré
        // qu'à côté d'un prénom, dans une ligne de deux mots (« Mustapha laamoum »).
        let capital = t.chars().next().map(|c| c.is_uppercase()).unwrap_or(false);
        if !capital && !(toks.len() == 2 && i == 1) {
            return false;
        }
    }
    first_name
}

/// « 16 avenue d'Aligre », « Boulevard des Maréchaux, Palaiseau ».
fn is_address_line(words: &[String]) -> bool {
    match words {
        [n, street, ..] if n.chars().all(|c| c.is_ascii_digit()) && n.len() <= 4 && STREET_WORDS.contains(&street.as_str()) => true,
        [street, link, ..] if STREET_WORDS.contains(&street.as_str()) && matches!(link.as_str(), "de" | "du" | "des" | "d" | "of") => true,
        _ => false,
    }
}

/// Intertitre : numérotation (`I.`, `1)`, `4.4.1.`, `A.`) ou mot de section en tête.
fn is_section_heading(line: &str, words: &[String]) -> bool {
    let first = line.split_whitespace().next().unwrap_or("");
    let roman = ["I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X"];
    let core = first.trim_end_matches(['.', ')', ':', '-', '–']);
    let punctuated = core.len() < first.len();
    if punctuated && (roman.contains(&core) || (core.chars().count() == 1 && core.chars().all(|c| c.is_ascii_uppercase()))) {
        return true;
    }
    // « 1) », « 4.4.1. », « 9. » ; ou « 1 Sous-groupes » (numéro court suivi d'une majuscule).
    let numbered = !core.is_empty() && core.chars().all(|c| c.is_ascii_digit() || c == '.') && core.chars().filter(|c| c.is_ascii_digit()).count() <= 2;
    if numbered && (punctuated || line.split_whitespace().nth(1).and_then(|w| w.chars().next()).map(|c| c.is_uppercase()).unwrap_or(false)) {
        return true;
    }
    if (roman.contains(&first) || first == "Partie" || first == "PARTIE") && words.len() <= 2 {
        return true;
    }
    // « I CAS PARTICULIERS », « II Étude du modèle » : numéro romain puis majuscule.
    if roman.contains(&first) && first != "X" && line.split_whitespace().nth(1).and_then(|w| w.chars().next()).map(|c| c.is_uppercase()).unwrap_or(false) {
        return true;
    }
    match words {
        [w, ..] if SECTION_WORDS.contains(&w.as_str()) => true,
        [_, w2, ..] if matches!(words[0].as_str(), "premiere" | "deuxieme" | "seconde" | "troisieme" | "first" | "second" | "third") && matches!(w2.as_str(), "partie" | "part") => true,
        _ => false,
    }
}

/// « 4 heures », « Durée : 4 heures » : la durée d'une épreuve.
fn is_duration_line(words: &[String]) -> bool {
    !words.is_empty()
        && words.iter().all(|w| {
            w.chars().all(|c| c.is_ascii_digit())
                || matches!(w.as_str(), "duree" | "h" | "heure" | "heures" | "hour" | "hours" | "min" | "minutes" | "mn")
                || (w.ends_with('h') && w[..w.len() - 1].chars().all(|c| c.is_ascii_digit()))
        })
}

/// Ligne coupée en plein milieu (« Épreuves anticipées du », « Concerts du »).
fn ends_dangling(line: &str) -> bool {
    let last = line.split_whitespace().last().unwrap_or("");
    let lw = last.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '’');
    // « Mathématiques A » : une lettre majuscule est une étiquette, pas un « à ».
    lw.chars().next().map(|c| c.is_lowercase()).unwrap_or(false)
        && matches!(
            fold(lw).as_str(),
            "du" | "de" | "des" | "la" | "le" | "les" | "et" | "ou" | "a" | "au" | "aux" | "en" | "par" | "pour" | "sur"
                | "avec" | "sans" | "un" | "une" | "l'" | "d'" | "of" | "the" | "and" | "or" | "to" | "for" | "in" | "on"
                | "with" | "by" | "at" | "an"
        )
}

const WEEKDAYS: &[&str] = &["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];

const MONTHS: &[&str] = &[
    "janvier", "fevrier", "mars", "avril", "mai", "juin", "juillet", "aout", "septembre", "octobre", "novembre",
    "decembre", "january", "february", "march", "april", "may", "june", "july", "august", "september", "october",
    "november", "december",
];

/// Ligne de date (« Palaiseau, le 01 octobre 2025 », « 12 mars 2024 », « À Palaiseau,
/// le XX mois 2023 ») : pas un titre. « Rapport d'activité octobre 2025 », qui a d'autres
/// mots, en reste un.
fn is_date_line(line: &str) -> bool {
    let words: Vec<String> = line.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(fold).collect();
    let low = fold(line);
    if (low.starts_with("a ") || low.starts_with("fait a ") || low.starts_with("fait le")) && low.contains(", le ") {
        return true;
    }
    let has_year = words.iter().any(|w| crate::text::is_year(w));
    let has_month = words.iter().any(|w| MONTHS.contains(&w.as_str()));
    // « Pour lundi 12 décembre 2022 » : une échéance.
    if has_month && words.iter().any(|w| WEEKDAYS.contains(&w.as_str())) {
        return true;
    }
    let slashed = line.split_whitespace().any(|w| w.matches('/').count() == 2 && w.chars().filter(|c| c.is_ascii_digit()).count() >= 6);
    if !(has_year && has_month) && !slashed {
        return false;
    }
    let other = words
        .iter()
        .filter(|w| !w.chars().all(|c| c.is_ascii_digit()) && !MONTHS.contains(&w.as_str()) && !WEEKDAYS.contains(&w.as_str()) && !matches!(w.as_str(), "le" | "er" | "the" | "of" | "du" | "fait" | "a" | "pour" | "for" | "avant"))
        .count();
    other <= 1
}

/// Note d'une ligne candidate au titre (`None` : à écarter d'office).
fn title_line_score(line: &str, position: usize, repeats: usize) -> Option<f32> {
    let n = line.chars().count();
    let word_count = line.split_whitespace().count();
    if !(6..=90).contains(&n) || !(2..=14).contains(&word_count) {
        return None;
    }
    let letters = line.chars().filter(|c| c.is_alphabetic()).count();
    if (letters as f32) < 0.6 * n as f32 {
        return None;
    }
    let low = fold(line);
    let low = low.trim_start_matches(|c: char| !c.is_alphanumeric());
    if NOT_A_TITLE.iter().any(|p| low.starts_with(&fold(p))) || is_date_line(line) || !is_plausible_title(line) || ends_dangling(line) {
        return None;
    }
    let words: Vec<String> = line.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(fold).collect();
    if is_institution_line(&words) || is_person_line(line, &words) || is_address_line(&words) || is_duration_line(&words) {
        return None;
    }
    // Ligne de tableau (« 2 2173.85 - NOM (Prénom) ») : deux nombres en tête.
    if words.len() >= 2 && words[0].chars().all(|c| c.is_ascii_digit()) && line.split_whitespace().nth(1).map(|w| w.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',')).unwrap_or(false) {
        return None;
    }
    let mut score = 3.0 - position as f32 * 0.15 + repeats.saturating_sub(1).min(3) as f32 * 0.8;
    if line.ends_with('.') || line.ends_with(',') || line.ends_with(':') || line.ends_with(';') {
        score -= 2.0;
    }
    // Une ligne qui commence par une minuscule continue une phrase : ce n'est pas un titre.
    if line.chars().next().map(|c| c.is_lowercase()).unwrap_or(false) {
        score -= 2.5;
    }
    // Une phrase faite surtout de mots vides (« de la », « que le »…) non plus.
    let empty = words.iter().filter(|t| crate::text::is_stopword(t)).count();
    if word_count >= 5 && empty * 2 > word_count {
        score -= 1.0;
    }
    if is_section_heading(line, &words) {
        score -= 2.5;
    }
    // La nature du document (« Corrigé », « Compte-rendu ») aide, surtout avec un sujet ;
    // « Concours d'admission 2016 » seul est un en-tête.
    if words.iter().any(|w| DOC_TYPE_WORDS.contains(&w.as_str())) {
        score += if says_a_subject(line) { 1.0 } else { 0.3 };
    }
    // Une phrase (« Le théâtre n'est en aucun cas responsable… », « Il vous permet… »)
    // plutôt qu'un titre.
    if words.iter().any(|w| {
        matches!(w.as_str(), "est" | "sont" | "is" | "are" | "was" | "were" | "sera" | "doit" | "must" | "should" | "permet" | "vous" | "nous" | "you" | "we" | "je" | "il" | "elle")
    }) {
        score -= 1.5;
    }
    // « Corrigé rédigé par Denis X », « Proposé par A. Y » : une signature.
    if words.windows(2).any(|p| matches!(p[0].as_str(), "par" | "by") && (FIRST_NAMES.contains(&p[1].as_str()) || p[1].len() == 1)) {
        score -= 2.5;
    }
    if word_count > 9 {
        score -= (word_count - 9) as f32 * 0.2;
    }
    Some(score)
}

/// Titre probable d'un document d'après son texte : une ligne courte du début, de
/// préférence répétée en en-tête de page (`ACV Biométhane — Fiche ISDND`), ni en-tête
/// d'établissement, ni signature, ni intertitre, ni débris de reconnaissance de texte.
pub fn title_from_text(text: &str) -> Option<String> {
    use std::collections::HashMap;
    let text = crate::text::compose(text);
    // Titres Markdown : « # Berkeley Humanoid Lite » → « Berkeley Humanoid Lite ».
    let lines: Vec<&str> = text.lines().map(|l| l.trim().trim_start_matches('#').trim()).filter(|l| !l.is_empty()).take(600).collect();
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for l in &lines {
        *counts.entry(l).or_insert(0) += 1;
    }
    let mut best: Option<(f32, &str)> = None;
    for (i, l) in lines.iter().take(25).enumerate() {
        let Some(score) = title_line_score(l, i, counts[l]) else { continue };
        if best.map(|b| score > b.0).unwrap_or(true) {
            best = Some((score, l));
        }
    }
    best.filter(|b| b.0 > 0.5).map(|(_, l)| unshout(&sanitize_component(l)))
}

/// Un titre (déclaré dans les propriétés, ou déduit) est-il présentable comme nom ?
fn is_presentable_title(t: &str) -> bool {
    let low = fold(t);
    let low = low.trim_start_matches(|c: char| !c.is_alphanumeric()).to_string();
    let words: Vec<String> = t.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(fold).collect();
    // Ancien nom de fichier laissé dans les propriétés (« cv_final.docx »).
    let file_like = [".pdf", ".doc", ".docx", ".ppt", ".pptx", ".xls", ".xlsx", ".tex", ".dvi", ".odt", ".rtf", ".indd", ".jpg", ".png"]
        .iter()
        .any(|e| low.ends_with(e));
    !file_like
        && is_plausible_title(t)
        && !NOT_A_TITLE.iter().any(|p| low.starts_with(&fold(p)))
        && !is_institution_line(&words)
        && !is_person_line(t, &words)
        && !is_date_line(t)
        && !is_duration_line(&words)
        && !is_address_line(&words)
        && !ends_dangling(t)
        && !matches!(low.as_str(), "title" | "titre" | "untitled" | "sans titre" | "document" | "powerpoint presentation" | "presentation powerpoint")
        && !low.starts_with("document1")
        && !low.starts_with("layout")
        && !low.starts_with("mise en page")
}

/// Texte lu par reconnaissance (photo, capture, scan) qui ressemble à un document : assez
/// de vrais mots, et une majorité de mots lisibles. Une photo de vacances avec un panneau
/// au fond donne trois débris (« Ni NON ») : on n'en tire ni titre ni mots-clés.
pub fn looks_like_document(text: &str, min_words: usize) -> bool {
    let text = crate::text::compose(text);
    let (mut real, mut total) = (0usize, 0usize);
    for raw in text.split_whitespace().take(3000) {
        if letter_count(raw) == 0 {
            continue; // nombres, ponctuation : neutres
        }
        total += 1;
        let w = raw.trim_matches(|c: char| !c.is_alphanumeric());
        let letters = letter_count(w);
        let vowel = fold(w).chars().any(|c| "aeiouy".contains(c));
        if letters >= 2 && is_clean_title_word(raw) && (letters < 3 || vowel) {
            real += 1;
        }
    }
    real >= min_words && real as f32 >= 0.65 * total as f32
}

/// Libellé français d'une catégorie, pour les noms de repli.
fn kind_label(kind: FileKind) -> &'static str {
    match kind {
        FileKind::Image => "Image",
        FileKind::Video => "Vidéo",
        FileKind::Audio => "Audio",
        FileKind::Spreadsheet => "Tableau",
        FileKind::Presentation => "Présentation",
        FileKind::Archive => "Archive",
        FileKind::Installer => "Installeur",
        _ => "Document",
    }
}

/// Le titre déclaré dans les propriétés d'un document est souvent celui du modèle
/// réutilisé (« Materials for Energy [PHY563] » dans un cours d'économie circulaire) :
/// on ne le garde que s'il partage au moins un mot avec les mots-clés du contenu.
pub fn title_fits_content(title: &str, content_stems: &[String]) -> bool {
    if content_stems.len() < 8 {
        return true; // trop peu de texte pour en juger
    }
    let words: Vec<String> = crate::text::stems(title).into_iter().filter(|s| s.chars().any(|c| c.is_alphabetic())).collect();
    if words.is_empty() {
        return false;
    }
    let shared = words.iter().filter(|s| content_stems.contains(s)).count();
    // Au moins la moitié des mots du titre se retrouvent dans le texte.
    shared * 2 >= words.len()
}

/// Contexte disponible pour proposer des noms.
#[derive(Debug, Clone, Default)]
pub struct NameContext {
    /// Site d'origine (`edf.fr`), s'il est connu.
    pub host: Option<String>,
    /// Titre interne du document (métadonnées PDF/Office), s'il est connu.
    pub document_title: Option<String>,
    /// Titre déduit du texte (première ligne marquante), s'il est connu.
    pub content_title: Option<String>,
    /// Principaux mots du contenu, tels qu'écrits (repli quand il n'y a pas de titre).
    pub keywords: Vec<String>,
}

/// Nom fait seulement de sigles et de numéros (`TD MSA 01 GYR`, `ODG`, `2122DS5`) :
/// exact mais muet pour qui ne connaît pas le code.
fn is_cryptic_stem(stem: &str) -> bool {
    let words = crate::text::split_words(stem);
    // Une date (« PR Nov 15 2024 », « DS04 (2019-2020) ») suffit à situer le fichier.
    let dated = words.iter().any(|w| crate::text::is_year(w) || MONTHS.iter().any(|m| fold(w) == *m || (w.len() >= 3 && m.starts_with(&fold(w)))));
    !words.is_empty()
        && !dated
        && !words.iter().any(|w| {
            let f = fold(w);
            letter_count(w) >= 4 && w.chars().all(|c| c.is_alphabetic()) && f.chars().any(|c| "aeiouy".contains(c)) && !is_gibberish_word(w)
        })
}

/// Racine d'un mot qui dit le genre du document ou d'une section (`corrig`, `exercic`,
/// `devoir`, `concour`) plutôt que son sujet : il rapproche de trop de dossiers.
pub fn is_doc_type_stem(st: &str) -> bool {
    DOC_TYPE_WORDS.iter().chain(SECTION_WORDS.iter()).any(|w| crate::text::stem(w) == st)
        || matches!(st, "surveill" | "maison" | "specifiqu" | "session" | "filier" | "exo" | "un" | "quelqu")
}

/// Titre nettoyé, s'il peut servir de nom (ni outil, ni débris, ni en-tête).
fn usable_title(t: &str, kind: FileKind) -> Option<String> {
    let t = clean_stem(t, kind);
    // Titres d'outils sans intérêt : « Microsoft Word - x.docx », « Untitled », « Diapositive 1 »…
    let low = fold(&t);
    let junk = low.starts_with("microsoft word") || low.starts_with("microsoft powerpoint") || low.starts_with("diapositive") || low.starts_with("slide ");
    (!junk && !is_meaningless_stem(&t) && t.chars().count() >= 4 && is_presentable_title(&t)).then_some(t)
}

/// Le titre du document retenu pour le nommer (déclaré s'il est sérieux, sinon déduit du
/// texte) : le moteur s'en sert aussi pour comparer le fichier aux dossiers.
pub fn best_title(file_name: &str, ctx: &NameContext) -> Option<String> {
    let kind = FileKind::from_ext(&split_name(file_name).1);
    ctx.document_title
        .as_deref()
        .filter(|t| is_presentable_title(t))
        .and_then(|t| usable_title(t, kind))
        .or_else(|| ctx.content_title.as_deref().and_then(|t| usable_title(t, kind)))
}

/// Le titre parle-t-il d'un sujet (« Faisceaux de Bessel ») et pas seulement du genre de
/// document (« Devoir surveillé », « Concours d'admission 2009 », « Un corrigé ») ?
fn says_a_subject(title: &str) -> bool {
    title.split(|c: char| !c.is_alphanumeric()).filter(|w| letter_count(w) >= 4).any(|w| {
        let f = fold(w);
        !DOC_TYPE_WORDS.contains(&f.as_str())
            && !matches!(f.as_str(), "surveille" | "maison" | "specifique" | "session" | "filiere" | "premiere" | "deuxieme" | "seconde")
            && !crate::text::is_stopword(&f) && !MONTHS.contains(&f.as_str()) && !GENERIC_WORDS.contains(&f.as_str())
    })
}

/// Propositions de noms (racines, sans extension), la première étant la recommandée.
/// Toujours au moins une, au plus trois, sans doublon.
pub fn propose_names(file_name: &str, ctx: &NameContext) -> Vec<String> {
    let (stem, ext) = split_name(file_name);
    let kind = FileKind::from_ext(&ext);
    let cleaned = clean_stem(&stem, kind);
    let mut out: Vec<String> = Vec::new();
    let mut push = |s: String| {
        let s = sanitize_component(&s);
        // Doublons à la casse et aux apostrophes près (« CHAPITRE 3 Révisions d’algèbre »).
        if !s.is_empty() && !out.iter().any(|o| fold(o) == fold(&s)) && out.len() < 3 {
            out.push(s);
        }
    };

    let usable = |t: &str| usable_title(t, kind);
    let title = ctx.document_title.as_deref().filter(|t| is_presentable_title(t)).and_then(usable);
    let content_title = ctx.content_title.as_deref().and_then(usable);
    // Mots-clés en guise de nom : seulement s'ils sont nets (pas « Tel existe puis »).
    let strong: Vec<&String> = ctx.keywords.iter().take(3).filter(|k| letter_count(k) >= 5).collect();
    let from_keywords = (ctx.keywords.len() >= 2 && strong.len() >= 2)
        .then(|| capitalize_first(&ctx.keywords.iter().take(3).cloned().collect::<Vec<_>>().join(" ")))
        .and_then(|t| usable(&t));

    if is_meaningless_stem(&cleaned) {
        // Le nom ne dit rien : on part du contenu.
        for t in [title.clone(), content_title.clone()].into_iter().flatten() {
            push(t);
        }
        // « Document EDF » dit quelque chose ; « Document Yahoo » (une messagerie) non.
        if let Some(brand) = ctx.host.as_deref().filter(|h| !crate::zone::is_carrier(h)).and_then(brand_of) {
            push(format!("{} {}", kind_label(kind), brand));
        }
        if let Some(k) = from_keywords {
            push(k);
        }
        push(cleaned.clone());
    } else {
        // Un code (`TD MSA 01 GYR`) gagne à être suivi de son titre : « TD MSA 01 GYR - Gyropode Segway ».
        let best = title.clone().or_else(|| content_title.clone());
        if let Some(t) = best.filter(|t| is_cryptic_stem(&cleaned) && cleaned.chars().count() <= 20 && t.chars().count() <= 45 && says_a_subject(t)) {
            push(format!("{cleaned} - {t}"));
        }
        push(cleaned.clone());
        for t in [title, content_title].into_iter().flatten() {
            push(t);
        }
    }
    let original = sanitize_component(&stem);
    push(original);
    out
}

/// Le titre déclaré dans les propriétés d'un document est souvent celui du modèle
/// réutilisé : on le garde si au moins la moitié de ses mots se retrouvent dans le texte.
pub fn title_fits_text(title: &str, text: &str) -> bool {
    let head: String = text.chars().take(40_000).collect();
    if head.split_whitespace().count() < 40 {
        return true; // trop peu de texte pour en juger
    }
    let present: std::collections::HashSet<String> = crate::text::stems(&head).into_iter().collect();
    let words: Vec<String> = crate::text::stems(title).into_iter().filter(|s| s.chars().any(|c| c.is_alphabetic())).collect();
    if words.is_empty() {
        return false;
    }
    let shared = words.iter().filter(|s| present.contains(*s)).count();
    shared * 2 >= words.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clean(name: &str) -> String {
        let (stem, ext) = split_name(name);
        clean_stem(&stem, FileKind::from_ext(&ext))
    }

    #[test]
    fn split_names() {
        assert_eq!(split_name("Facture.pdf"), ("Facture".into(), "pdf".into()));
        assert_eq!(split_name("archive.tar.gz"), ("archive".into(), "tar.gz".into()));
        assert_eq!(split_name("README"), ("README".into(), "".into()));
        assert_eq!(split_name(".env"), (".env".into(), "".into()));
        assert_eq!(split_name("Rapport v2.final version"), ("Rapport v2.final version".into(), "".into()));
    }

    #[test]
    fn cleans_common_mess() {
        assert_eq!(clean("facture_edf_octobre (1).pdf"), "Facture edf octobre");
        assert_eq!(clean("Copie de Budget 2026 - Copie.xlsx"), "Budget 2026");
        assert_eq!(clean("TD3-micro-economie.pdf"), "TD3 micro economie");
        assert_eq!(clean("Facture%20EDF%20Octobre.pdf"), "Facture EDF Octobre");
        assert_eq!(clean("Releve_20261001_9f8a7b6c5d4e.pdf"), "Releve 2026-10-01");
        assert_eq!(clean("TITRE DU RAPPORT DE STAGE.docx"), "Titre du rapport de stage");
        assert_eq!(clean("DM ANGLAIS VF.docx"), "DM anglais VF");
        assert_eq!(clean("rapport.final.v2.docx"), "Rapport final v2");
        assert_eq!(clean("Note 2.5 sur 3.pdf"), "Note 2.5 sur 3");
    }

    #[test]
    fn rewrites_device_names() {
        assert_eq!(clean("IMG_20240311_142233.jpg"), "Photo 2024-03-11 14h22");
        assert_eq!(clean("PXL_20240311_142233123.jpg"), "Photo 2024-03-11 14h22");
        assert_eq!(clean("VID_20240311_142233.mp4"), "Vidéo 2024-03-11 14h22");
        assert_eq!(clean("IMG-20240311-WA0001.jpg"), "Photo WhatsApp 2024-03-11");
        assert_eq!(clean("WhatsApp Image 2024-03-11 at 14.22.33.jpeg"), "Photo WhatsApp 2024-03-11 14h22");
        assert_eq!(clean("Screenshot 2024-03-11 142233.png"), "Capture d'écran 2024-03-11 14h22");
        assert_eq!(clean("Capture d’écran 2024-03-11 142233.png"), "Capture d'écran 2024-03-11 14h22");
        assert_eq!(clean("Screen Shot 2024-03-11 at 14.22.33.png"), "Capture d'écran 2024-03-11 14h22");
        assert_eq!(clean("WhatsApp Scan 2024-12-20 at 17.17.10 (1).pdf"), "Scan WhatsApp 2024-12-20 17h17");
        assert_eq!(clean("WhatsApp Audio 2024-12-20 at 17.17.10.opus"), "Audio WhatsApp 2024-12-20 17h17");
    }

    #[test]
    fn sanitizes_for_windows() {
        assert_eq!(sanitize_component("a<b>c:d\"e/f\\g|h?i*j"), "a b c d e f g h i j");
        assert_eq!(sanitize_component("CON"), "CON_");
        assert_eq!(sanitize_component("com1"), "com1_");
        assert_eq!(sanitize_component("rapport. "), "rapport");
        assert!(sanitize_component(&"mot ".repeat(80)).chars().count() <= MAX_STEM_CHARS);
    }

    #[test]
    fn gibberish_names_take_the_document_title() {
        assert!(is_gibberish_word("fejbchdshj"));
        assert!(is_gibberish_word("dhjsbcxhj"));
        assert!(!is_gibberish_word("biomethane"));
        assert!(!is_gibberish_word("Microéconomie"));
        assert!(is_meaningless_stem("fejbchdshj"));
        assert!(is_meaningless_stem("hjbb"));
        assert!(!is_meaningless_stem("SNCF"));
        assert!(!is_meaningless_stem("TD3"));
        assert!(is_meaningless_stem("document (3)"));
        assert!(!is_meaningless_stem("Facture EDF"));
        // L'appareil et la date seulement : le contenu dira mieux.
        assert!(is_meaningless_stem("WhatsApp Image 2026-10-05 at 17.58.12"));
        assert!(is_meaningless_stem("WhatsApp Scan 2024-12-20 at 17.17.10 (1)"));
        assert!(is_meaningless_stem("Capture d'écran 2026-10-10 221530"));
        assert!(is_meaningless_stem("PXL_20261009_181502123"));
        assert!(!is_meaningless_stem("Capture budget voyage"));

        let text = "ACV Biométhane — Fiche ISDND\n\nETUDE DE CAS - ACV DU BIOMETHANE\n\nFiche filière : Installations de Stockage\n\
                    Périmètre et définition (rappel)\nCasiers d'enfouissement de déchets non dangereux ; la dégradation.\n\
                    Source : ADEME/GRDF — page 1\nACV Biométhane — Fiche ISDND\nSource : ADEME — page 2\n";
        assert_eq!(title_from_text(text).as_deref(), Some("ACV Biométhane — Fiche ISDND"));

        let ctx = NameContext { content_title: title_from_text(text), keywords: vec!["biométhane".into(), "isdnd".into()], ..Default::default() };
        let names = propose_names("fejbchdshj.pdf", &ctx);
        assert_eq!(names[0], "ACV Biométhane — Fiche ISDND");
        assert_eq!(names.last().map(String::as_str), Some("Fejbchdshj"));

        let no_title = NameContext { keywords: vec!["biométhane".into(), "isdnd".into(), "déchets".into()], ..Default::default() };
        assert_eq!(propose_names("dhjsbcxhj.pdf", &no_title)[0], "Biométhane isdnd déchets");
    }

    #[test]
    fn titles_skip_boilerplate() {
        let ticket = "This is your e-ticket. Please show at check-in.\nVoucher PAID\nBooking ID # 12GO26361180\nITINERARY: 1 My Dinh - 259 Nguyen Trai, Ha Tuan Buslines\n";
        let t = title_from_text(ticket);
        assert!(t.as_deref().map(|t| !t.starts_with("This is") && !t.starts_with("Voucher")).unwrap_or(true), "{t:?}");
        assert_eq!(title_from_text(""), None);
    }

    #[test]
    fn stale_declared_titles_are_dropped() {
        let content: Vec<String> = crate::text::keywords(
            "Life cycle assessment and circular economy. Session 3: recycling, reuse, LCA of materials, circular business models, economy.",
            30,
        )
        .into_iter()
        .map(|k| k.stem)
        .collect();
        assert!(!title_fits_content("Materials for Energy [PHY563] Chemical Energy Materials 08 02 2017", &content));
        assert!(title_fits_content("Circular economy - session 3", &content));
        assert!(title_fits_content("Anything", &[]));
    }

    #[test]
    fn decodes_underscore_url_encoding() {
        assert_eq!(
            clean("Chapitre_203_20_3A_20R_C3_A9visions_20d_27alg_C3_A8bre_20lin_C3_A9aire.pdf"),
            "Chapitre 3 Révisions d'algèbre linéaire"
        );
        // Pas d'indice net : on ne touche à rien.
        assert_eq!(clean("rapport_2023_2024.pdf"), "Rapport 2023 2024");
        assert_eq!(clean("photo_20ans_C3.jpg"), "Photo 20ans C3");
    }

    #[test]
    fn titles_skip_dates_names_and_markdown() {
        assert_eq!(title_from_text("Palaiseau, le 01 octobre 2025\nDirective de soutenance\n").as_deref(), Some("Directive de soutenance"));
        assert_eq!(title_from_text("Name Violette\nCurriculum vitae de Violette Fiant\n").as_deref(), Some("Curriculum vitae de Violette Fiant"));
        assert_eq!(title_from_text("# Berkeley Humanoid Lite\n\nAn open-source humanoid.\n").as_deref(), Some("Berkeley Humanoid Lite"));
        assert_eq!(title_from_text("Rapport d'activité octobre 2025\n").as_deref(), Some("Rapport d'activité octobre 2025"));
        assert_eq!(sanitize_component("Violette Fiant \u{84} CV"), "Violette Fiant CV");
    }

    #[test]
    fn titles_from_scans_skip_sentence_fragments() {
        // Texte lu par OCR : la première ligne continue une phrase de la page précédente.
        let ocr = "le résultat de la dernière question de la partie 3\nDevoir surveillé n°9\nExercice 1. Soit G un groupe fini.\n";
        assert_eq!(title_from_text(ocr).as_deref(), Some("Devoir surveillé n°9"));
    }

    #[test]
    fn device_names_take_the_content_title() {
        let ctx = NameContext { content_title: Some("Billet de train - Paris Lyon".into()), ..Default::default() };
        assert_eq!(propose_names("Capture d'écran 2026-10-10 221530.png", &ctx)[0], "Billet de train - Paris Lyon");
        // Sans contenu, le nom reste celui de l'appareil, nettoyé.
        let none = NameContext::default();
        assert!(propose_names("WhatsApp Image 2026-10-05 at 17.58.12.jpeg", &none)[0].contains("WhatsApp"));
    }

    #[test]
    fn generic_detection() {
        assert!(is_generic_stem("document"));
        assert!(is_generic_stem("scan_0042"));
        assert!(is_generic_stem("1696943023"));
        assert!(is_generic_stem("Sans titre"));
        assert!(!is_generic_stem("Facture EDF"));
    }

    #[test]
    fn proposes_names() {
        let ctx = NameContext { host: Some("factures.edf.fr".into()), ..Default::default() };
        assert_eq!(propose_names("document (3).pdf", &ctx), vec!["Document EDF", "Document", "document (3)"]);

        let none = NameContext::default();
        assert_eq!(propose_names("facture_edf_octobre.pdf", &none), vec!["Facture edf octobre", "facture_edf_octobre"]);
        assert_eq!(propose_names("Rapport.pdf", &none), vec!["Rapport"]);

        let mail = NameContext { host: Some("mail.yahoo.com".into()), content_title: Some("Sous-groupes finis de GLn(Z)".into()), ..Default::default() };
        let names = propose_names("WhatsApp Scan 2024-12-20 at 17.17.10 (1).pdf", &mail);
        assert_eq!(names[0], "Sous-groupes finis de GLn(Z)");
        assert!(!names.iter().any(|n| n.contains("Yahoo")), "{names:?}");

        let titled = NameContext { document_title: Some("Contrat de location - Appartement".into()), ..Default::default() };
        assert_eq!(propose_names("scan_0042.pdf", &titled)[0], "Contrat de location - Appartement");
    }

    #[test]
    fn titles_reject_ocr_debris() {
        assert!(!is_plausible_title("Circulaire n• 2MXvDEF,ocssA'"));
        assert!(!is_plausible_title("Ni NON"));
        assert!(!is_plausible_title("T aouf iki said"));
        assert!(!is_plausible_title("C orrigé de sujet"));
        assert!(!is_plausible_title("Corrig e pour serveur UPS"));
        assert!(!is_plausible_title("I EF pADC TDI j+ rGHJDR KNC 8"));
        assert!(!is_plausible_title("DEUXIÈME COMPOSITION DE MATHfiMATIQUES"));
        assert!(!is_plausible_title("usepackage{graphicx} % Required"));
        assert!(!is_plausible_title("ID,Project Name,Status,Owner"));
        assert!(is_plausible_title("Sous-groupes finis de GLn(Z)"));
        assert!(is_plausible_title("ACV Biométhane — Fiche ISDND"));
        assert!(is_plausible_title("CCP MP"));
        assert!(is_plausible_title("Aide-mémoire Python 3"));
        assert!(is_plausible_title("Bilan PowerPoint et ChatGPT"));
        // Photo d'un panneau : pas un document.
        assert!(!looks_like_document("Ni NON\nAkL K R\n", 12));
        assert!(looks_like_document(&"Le contrat de location est conclu pour une durée de trois ans à compter du premier octobre. ".repeat(2), 12));
    }

    #[test]
    fn titles_skip_headers_people_and_sections() {
        // En-tête d'établissement répété sur chaque page : on prend le vrai titre.
        let exam = "École polytechnique – écoles normales supérieures\nConcours d'admission 2016\nComposition de mathématiques A\n\
                    École polytechnique – écoles normales supérieures\nÉcole polytechnique – écoles normales supérieures\n";
        assert_eq!(title_from_text(exam).as_deref(), Some("Composition de mathématiques A"));
        assert_eq!(title_from_text("Lycée Victor-Hugo\nExercices d'optique\nI. Lentilles minces\n").as_deref(), Some("Exercices d'optique"));
        // Auteurs, signatures, adresses, durée, intertitres : jamais.
        assert_eq!(title_from_text("Paul Martin, Léa Dupont\nRésumé du livre\n").as_deref(), Some("Résumé du livre"));
        assert_eq!(title_from_text("16 avenue des Lilas\nBail d'habitation meublé\n").as_deref(), Some("Bail d'habitation meublé"));
        assert_eq!(title_from_text("4 heures\nMathématiques I\n").as_deref(), Some("Mathématiques I"));
        assert_eq!(title_from_text("Durée de l'épreuve 3 heures\nConvergence de la série\n").as_deref(), Some("Convergence de la série"));
        assert_eq!(title_from_text("Partie I\n1) Portée d'un tir\nRévision de mécanique\n").as_deref(), Some("Révision de mécanique"));
        assert_eq!(title_from_text("I CAS PARTICULIERS\nCorrigé de l'épreuve de maths 1\n").as_deref(), Some("Corrigé de l'épreuve de maths 1"));
        assert_eq!(title_from_text("Powered by TCPDF (www.tcpdf.org)\nPlease wait\n"), None);
        // Ligne coupée en fin de page.
        assert_eq!(title_from_text("Épreuves anticipées du\n"), None);
        // Accents décomposés (PDF faits sur Mac) recomposés.
        assert_eq!(title_from_text("Ine\u{301}galite\u{301}s de Bernstein\n").as_deref(), Some("Inégalités de Bernstein"));
    }

    #[test]
    fn names_from_codes_and_shared_files() {
        let ctx = |t: &str| NameContext { content_title: Some(t.into()), ..Default::default() };
        // Un code muet gagne son titre ; un code déjà daté ou un titre sans sujet, non.
        assert_eq!(propose_names("TD_MSA_01_GYR.pdf", &ctx("Gyropode Segway"))[0], "TD MSA 01 GYR - Gyropode Segway");
        assert_eq!(propose_names("DM10.pdf", &ctx("Faisceaux de Bessel"))[0], "DM10 - Faisceaux de Bessel");
        assert_eq!(propose_names("DS04 (2019-2020).pdf", &ctx("Devoir surveillé"))[0], "DS04 (2019-2020)");
        assert_eq!(propose_names("DS1.pdf", &ctx("Devoir surveillé"))[0], "DS1");
        assert_eq!(propose_names("PR Nov. 15 2024.pdf", &ctx("Our own worst enemies"))[0], "PR Nov 15 2024");
        // Identifiants de sites de partage, mentions de téléchargement, entités HTML.
        assert_eq!(clean("184869437-Electromagnetisme-2e-annee-MP.pdf"), "Electromagnetisme 2e annee MP");
        assert_eq!(clean("Physique-en-PCPC-Le-Cours-Complet-2022-PDF-Fr_compressed.pdf"), "Physique en PCPC Le Cours Complet 2022");
        assert_eq!(clean("Analyse pour l'agregation (Z-Library).pdf"), "Analyse pour l'agregation");
        assert_eq!(clean("milan-kundera-l39insoutenable-leacutegegravereteacute-de-l39ecirctre.pdf"), "Milan kundera l'insoutenable légèreté de l'être");
        assert_eq!(clean("19930315rioulthese.pdf"), "1993-03-15 rioulthese");
        assert_eq!(clean("Banque_X-ÉNS_2011_MP_Mathématiques.pdf"), "Banque X-ÉNS 2011 MP Mathématiques");
        assert_eq!(clean("ADS-Kelvin_révisé.pdf"), "ADS-Kelvin révisé");
        // Jetons aléatoires de billetterie retirés ; sigles, codes, prénoms et villes gardés.
        assert_eq!(clean("PARIS_GARE_DE_LYON-TOULON_15-07-24_DURAND_JEAN_K7QZPX_9fLmQwRt2XvB8nYcJ4sD.pdf"), "Paris gare de Lyon-Toulon 15-07-24 Durand Jean K7QZPX");
        assert_eq!(clean("2023 MP-MPI-PC RAPPORT ORAL ANGLAIS.pdf"), "2023 MP-MPI-PC rapport oral anglais");
        assert_eq!(clean("SCOTUS KEY RULINGS.docx"), "Scotus key rulings");
        assert_eq!(clean("AI_READING LIST.pdf"), "AI reading list");
        assert!(is_meaningless_stem("kQWERTYbzP7X"));
        assert!(is_meaningless_stem("17d27b98-e153-402f-8f1b-a08f7992775a"));
        assert_eq!(clean("kisspng-make-a-sundial-5b0694dad0ab13.4763728315271579788547.jpg"), "Kisspng make a sundial");
        assert!(!is_plausible_title("Goole crc es ree spplans 2)"));
        // Propriétés du document : un ancien nom de fichier ou un auteur ne font pas un titre.
        let declared = |t: &str| NameContext { document_title: Some(t.into()), ..Default::default() };
        assert_eq!(propose_names("scan_0042.pdf", &declared("Microsoft Word - cv_final.docx"))[0], "Scan 0042");
        assert_eq!(propose_names("scan_0042.pdf", &declared("Pascal Martin"))[0], "Scan 0042");
        assert_eq!(propose_names("scan_0042.pdf", &declared("Problème - Cœur et nilespace d'un endomorphisme"))[0], "Problème - Cœur et nilespace d'un endomorphisme");
        // Mots-clés trop vagues : pas de nom inventé.
        let vague = NameContext { keywords: vec!["tel".into(), "existe".into(), "puis".into()], ..Default::default() };
        assert_eq!(propose_names("005499626.pdf", &vague)[0], "005499626");
    }

    #[test]
    fn declared_titles_must_match_the_text() {
        let text = "Life cycle assessment and circular economy. Session 3: recycling, reuse, LCA of materials, circular business models. ".repeat(4);
        assert!(!title_fits_text("Materials for Energy [PHY563] Chemical Energy Materials 08 02 2017", &text));
        assert!(title_fits_text("Circular economy - session 3", &text));
        assert!(title_fits_text("Anything", "trop court"));
    }
}
