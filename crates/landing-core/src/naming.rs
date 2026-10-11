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

/// Mots courts gardés en minuscules lors de la remise en casse d'un nom TOUT EN MAJUSCULES.
const LOWER_SMALL_WORDS: &[&str] = &[
    "de", "du", "des", "la", "le", "les", "et", "en", "au", "aux", "un", "une", "a", "l", "d", "of",
    "the", "and", "to", "for", "in", "on",
];

/// `TITRE DU RAPPORT DE STAGE` → `Titre du rapport de stage` ; `DM ANGLAIS VF` → `DM anglais VF`.
/// Les mots de 3 lettres ou moins sont supposés être des sigles et restent en majuscules.
fn unshout(s: &str) -> String {
    let letters: Vec<char> = s.chars().filter(|c| c.is_alphabetic()).collect();
    let all_upper = !letters.is_empty() && letters.iter().all(|c| c.is_uppercase());
    let long_words = s.split_whitespace().filter(|w| w.chars().filter(|c| c.is_alphabetic()).count() >= 4).count();
    if !all_upper || long_words == 0 || s.split_whitespace().count() < 2 {
        return s.to_string();
    }
    let words: Vec<String> = s
        .split(' ')
        .map(|w| {
            let n = w.chars().filter(|c| c.is_alphabetic()).count();
            let lw = w.to_lowercase();
            if LOWER_SMALL_WORDS.contains(&fold(&lw).as_str()) {
                lw
            } else if n <= 3 {
                w.to_string()
            } else {
                lw
            }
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
                out.push_str(&d.iso());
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

/// Nettoie la racine d'un nom de fichier, sans rien inventer.
pub fn clean_stem(stem: &str, kind: FileKind) -> String {
    let decoded = underscore_decode(stem).unwrap_or_else(|| percent_decode(stem));
    let stripped = strip_copy_markers(&decoded);

    if let Some(device) = rewrite_device_name(&stripped, kind) {
        return sanitize_component(&device);
    }

    let mut s = stripped.replace('_', " ");
    if !s.contains(' ') && s.matches('+').count() >= 1 {
        s = s.replace('+', " ");
    }
    // Points et tirets utilisés comme séparateurs de mots (mais pas entre chiffres).
    let has_spaces = s.contains(' ');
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

    // Retire les identifiants techniques (hash, horodatages).
    let kept: Vec<&str> = s
        .split(' ')
        .filter(|w| !w.is_empty() && !(w.chars().all(|c| c.is_alphanumeric()) && is_noise_chunk(w)))
        .collect();
    let mut s = kept.join(" ");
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

/// Début de ligne qui n'introduit pas un titre (formules, mentions, adresses).
const NOT_A_TITLE: &[&str] = &[
    "page ", "this is", "dear ", "bonjour", "madame", "monsieur", "objet", "ref ", "réf", "date", "tel", "tél",
    "http", "www", "copyright", "©", "imprim", "print", "généré", "generated", "voucher", "invoice no", "n°",
    "version", "draft", "brouillon", "confidentiel", "confidential", "sommaire", "table des matières", "contents",
    "name", "surname", "first name", "last name", "nom :", "nom et prénom", "prénom", "email", "e-mail", "mail :",
    "phone", "téléphone", "address", "adresse",
];

const MONTHS: &[&str] = &[
    "janvier", "fevrier", "mars", "avril", "mai", "juin", "juillet", "aout", "septembre", "octobre", "novembre",
    "decembre", "january", "february", "march", "april", "may", "june", "july", "august", "september", "october",
    "november", "december",
];

/// Ligne de date (« Palaiseau, le 01 octobre 2025 », « 12 mars 2024 ») : pas un titre.
/// « Rapport d'activité octobre 2025 », qui a d'autres mots, en reste un.
fn is_date_line(line: &str) -> bool {
    let words: Vec<String> = line.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(fold).collect();
    let has_year = words.iter().any(|w| crate::text::is_year(w));
    let has_month = words.iter().any(|w| MONTHS.contains(&w.as_str()));
    let slashed = line.split_whitespace().any(|w| w.matches('/').count() == 2 && w.chars().filter(|c| c.is_ascii_digit()).count() >= 6);
    if !(has_year && has_month) && !slashed {
        return false;
    }
    let other = words
        .iter()
        .filter(|w| !w.chars().all(|c| c.is_ascii_digit()) && !MONTHS.contains(&w.as_str()) && !matches!(w.as_str(), "le" | "er" | "the" | "of" | "du" | "fait" | "a"))
        .count();
    other <= 1
}

/// Titre probable d'un document d'après son texte : une ligne courte du début, de
/// préférence répétée en en-tête de page (`ACV Biométhane — Fiche ISDND`).
pub fn title_from_text(text: &str) -> Option<String> {
    use std::collections::HashMap;
    // Titres Markdown : « # Berkeley Humanoid Lite » → « Berkeley Humanoid Lite ».
    let lines: Vec<&str> = text.lines().map(|l| l.trim().trim_start_matches('#').trim()).filter(|l| !l.is_empty()).take(600).collect();
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for l in &lines {
        *counts.entry(l).or_insert(0) += 1;
    }
    let mut best: Option<(f32, &str)> = None;
    for (i, l) in lines.iter().take(25).enumerate() {
        let n = l.chars().count();
        let words = l.split_whitespace().count();
        if !(6..=90).contains(&n) || !(2..=14).contains(&words) {
            continue;
        }
        let letters = l.chars().filter(|c| c.is_alphabetic()).count();
        if (letters as f32) < 0.6 * n as f32 {
            continue;
        }
        let low = fold(l);
        if NOT_A_TITLE.iter().any(|p| low.starts_with(&fold(p))) || is_date_line(l) {
            continue;
        }
        let mut score = 3.0 - i as f32 * 0.15 + (counts[l].saturating_sub(1)).min(5) as f32 * 1.5;
        if l.ends_with('.') || l.ends_with(',') || l.ends_with(':') || l.ends_with(';') {
            score -= 2.0;
        }
        // Une ligne qui commence par une minuscule continue une phrase : ce n'est pas un titre.
        if l.chars().next().map(|c| c.is_lowercase()).unwrap_or(false) {
            score -= 2.5;
        }
        // Une phrase faite surtout de mots vides (« de la », « que le »…) non plus.
        let toks: Vec<String> = l.split_whitespace().map(fold).collect();
        let empty = toks.iter().filter(|t| crate::text::is_stopword(t.trim_matches(|c: char| !c.is_alphanumeric()))).count();
        if words >= 5 && empty * 2 > words {
            score -= 1.0;
        }
        if best.map(|b| score > b.0).unwrap_or(true) {
            best = Some((score, l));
        }
    }
    best.filter(|b| b.0 > 0.5).map(|(_, l)| unshout(&sanitize_component(l)))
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

    let usable = |t: &str| {
        let t = clean_stem(t, kind);
        // Titres d'outils sans intérêt : « Microsoft Word - x.docx », « Untitled », « Diapositive 1 »…
        let low = fold(&t);
        let junk = low.starts_with("microsoft word") || low.starts_with("microsoft powerpoint") || low.starts_with("diapositive") || low.starts_with("slide ");
        (!junk && !is_meaningless_stem(&t) && t.chars().count() >= 4).then_some(t)
    };
    let title = ctx.document_title.as_deref().and_then(usable);
    let content_title = ctx.content_title.as_deref().and_then(usable);
    let from_keywords = (ctx.keywords.len() >= 2)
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
        push(cleaned.clone());
        for t in [title, content_title].into_iter().flatten() {
            push(t);
        }
    }
    let original = sanitize_component(&stem);
    push(original);
    out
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
}
