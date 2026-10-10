//! Lecture du texte des documents, sans dépendance et entièrement en local.
//!
//! - Office (`.docx`, `.pptx`, `.xlsx`) et OpenDocument (`.odt`, `.odp`, `.ods`) :
//!   archives ZIP de XML, lues avec [`crate::zip`].
//! - Texte, CSV, Markdown, HTML, RTF : lecture directe.
//! - PDF : traité par l'application (bibliothèque dédiée), pas ici.
//!
//! On ne garde que le début du texte : il sert à extraire des mots-clés pour choisir
//! un dossier, et à repérer localement les documents sensibles. Rien ne quitte le PC.

use crate::zip::Zip;

/// Texte gardé au maximum (caractères).
pub const MAX_TEXT_CHARS: usize = 120_000;
/// Taille maximale d'un fichier XML interne décompressé.
const MAX_XML_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Extracted {
    pub text: String,
    /// Titre déclaré dans les propriétés du document, s'il existe.
    pub title: Option<String>,
}

/// Extensions dont ce module sait lire le texte.
pub fn supports(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "docx" | "docm" | "dotx" | "pptx" | "pptm" | "ppsx" | "xlsx" | "xlsm" | "odt" | "odp" | "ods" | "txt"
            | "md" | "csv" | "tsv" | "json" | "xml" | "log" | "html" | "htm" | "rtf" | "tex"
    )
}

/// Extrait le texte d'un document à partir de son contenu brut.
pub fn extract_from_bytes(ext: &str, data: &[u8]) -> Option<Extracted> {
    let ext = ext.to_ascii_lowercase();
    let mut out = match ext.as_str() {
        "docx" | "docm" | "dotx" => office(data, |n| n == "word/document.xml" || n.starts_with("word/header") || n.starts_with("word/footnotes"), "docProps/core.xml")?,
        "pptx" | "pptm" | "ppsx" => office(data, |n| n.starts_with("ppt/slides/slide") && n.ends_with(".xml"), "docProps/core.xml")?,
        "xlsx" | "xlsm" => office(data, |n| n == "xl/sharedStrings.xml" || n.starts_with("xl/worksheets/sheet1"), "docProps/core.xml")?,
        "odt" | "odp" | "ods" => office(data, |n| n == "content.xml", "meta.xml")?,
        "html" | "htm" => Extracted { text: html_text(&decode_text(data)), title: html_title(&decode_text(data)) },
        "rtf" => Extracted { text: rtf_text(&decode_text(data)), title: None },
        "txt" | "md" | "csv" | "tsv" | "json" | "xml" | "log" | "tex" => Extracted { text: tidy_lines(&decode_text(data)), title: None },
        _ => return None,
    };
    if out.text.chars().count() > MAX_TEXT_CHARS {
        out.text = out.text.chars().take(MAX_TEXT_CHARS).collect();
    }
    Some(out)
}

/// Numéro de diapositive pour trier `slide2.xml` avant `slide10.xml`.
fn slide_number(name: &str) -> u32 {
    name.trim_end_matches(".xml").chars().rev().take_while(|c| c.is_ascii_digit()).collect::<String>().chars().rev().collect::<String>().parse().unwrap_or(0)
}

fn office(data: &[u8], wanted: impl Fn(&str) -> bool, meta: &str) -> Option<Extracted> {
    let zip = Zip::open(data)?;
    let mut parts: Vec<&crate::zip::Entry> = zip.entries.iter().filter(|e| wanted(&e.name)).collect();
    parts.sort_by_key(|e| (slide_number(&e.name), e.name.clone()));
    let mut text = String::new();
    for e in parts {
        if text.len() > MAX_TEXT_CHARS * 2 {
            break;
        }
        if let Some(xml) = zip.read_entry(e, MAX_XML_BYTES) {
            text.push_str(&xml_text(&String::from_utf8_lossy(&xml)));
            text.push(' ');
        }
    }
    let title = zip
        .read(meta, 256 * 1024)
        .and_then(|x| tag_content(&String::from_utf8_lossy(&x), "dc:title"))
        .map(|t| decode_entities(&t).trim().to_string())
        .filter(|t| !t.is_empty());
    Some(Extracted { text: tidy_lines(&text), title })
}

/// Espaces normalisés dans chaque ligne, lignes vides retirées (les sauts de ligne
/// sont gardés : ils servent à repérer le titre).
pub fn tidy_lines(s: &str) -> String {
    s.lines().map(collapse_spaces).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
}

/// Contenu brut du premier élément `<tag>…</tag>`.
fn tag_content(xml: &str, tag: &str) -> Option<String> {
    let open = xml.find(&format!("<{tag}"))?;
    let start = open + xml[open..].find('>')? + 1;
    let end = start + xml[start..].find(&format!("</{tag}>"))?;
    Some(xml[start..end].to_string())
}

/// Éléments (partie locale) qui terminent une ligne : paragraphes, titres, sauts.
const LINE_TAGS: &[&str] = &["p", "h", "br", "cr", "si", "row", "tr", "li", "line-break", "title", "list-item"];
/// Éléments qui séparent seulement deux mots.
const SPACE_TAGS: &[&str] = &["tab", "s", "td", "tc", "c", "table-cell"];

/// Texte d'un document XML : contenu des nœuds texte, avec des espaces aux fins de
/// paragraphe (et sans couper les mots répartis sur plusieurs balises de mise en forme).
pub fn xml_text(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len() / 3);
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
        out.push_str(&rest[..lt]);
        let after = &rest[lt + 1..];
        let Some(gt) = after.find('>') else { break };
        let tag = &after[..gt];
        let name = tag.trim_start_matches('/').split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("");
        let local = name.rsplit(':').next().unwrap_or(name);
        if tag.starts_with('/') || tag.ends_with('/') {
            if LINE_TAGS.contains(&local) {
                out.push('\n');
            } else if SPACE_TAGS.contains(&local) {
                out.push(' ');
            }
        }
        rest = &after[gt + 1..];
    }
    decode_entities(&out)
}

/// Décode les entités XML/HTML courantes.
pub fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp..];
        match after.find(';') {
            Some(semi) if semi <= 10 => {
                let ent = &after[1..semi];
                let decoded = match ent {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    "nbsp" => Some(' '),
                    "eacute" => Some('é'),
                    "egrave" => Some('è'),
                    "agrave" => Some('à'),
                    "ccedil" => Some('ç'),
                    _ if ent.starts_with("#x") || ent.starts_with("#X") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32),
                    _ if ent.starts_with('#') => ent[1..].parse().ok().and_then(char::from_u32),
                    _ => None,
                };
                match decoded {
                    Some(c) => {
                        out.push(c);
                        rest = &after[semi + 1..];
                    }
                    None => {
                        out.push('&');
                        rest = &after[1..];
                    }
                }
            }
            _ => {
                out.push('&');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Texte lisible d'une page HTML (sans scripts ni styles).
pub fn html_text(html: &str) -> String {
    let mut s = html.to_string();
    for tag in ["script", "style", "noscript"] {
        loop {
            let lower = s.to_ascii_lowercase();
            let Some(start) = lower.find(&format!("<{tag}")) else { break };
            let end = lower[start..].find(&format!("</{tag}>")).map(|e| start + e + tag.len() + 3).unwrap_or(s.len());
            s.replace_range(start..end, " ");
        }
    }
    let mut out = String::with_capacity(s.len() / 2);
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    collapse_spaces(&decode_entities(&out))
}

fn html_title(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let start = lower.find("<title")?;
    let start = start + lower[start..].find('>')? + 1;
    let end = start + lower[start..].find("</title>")?;
    let t = collapse_spaces(&decode_entities(&html[start..end]));
    (!t.is_empty()).then_some(t)
}

/// Texte approximatif d'un RTF : retire les mots de contrôle et les groupes techniques.
pub fn rtf_text(rtf: &str) -> String {
    const SKIP: &[&str] = &[
        "\\*", "\\fonttbl", "\\colortbl", "\\stylesheet", "\\info", "\\pict", "\\themedata", "\\datastore",
        "\\latentstyles", "\\listtable", "\\listoverridetable", "\\rsidtbl", "\\generator", "\\xmlnstbl",
    ];
    let b: Vec<char> = rtf.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            '{' => {
                let ahead: String = b[i + 1..(i + 20).min(b.len())].iter().collect();
                if SKIP.iter().any(|t| ahead.starts_with(t)) {
                    // Groupe technique : on le saute en entier.
                    let mut depth = 0i32;
                    while i < b.len() {
                        match b[i] {
                            '\\' => {
                                i += 2;
                                continue;
                            }
                            '{' => depth += 1,
                            '}' => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            _ => {}
                        }
                        i += 1;
                    }
                }
                i += 1;
            }
            '}' | '\r' | '\n' => i += 1,
            '\\' => {
                i += 1;
                let Some(&n) = b.get(i) else { break };
                if n.is_ascii_alphabetic() {
                    let mut word = String::new();
                    while i < b.len() && b[i].is_ascii_alphabetic() {
                        word.push(b[i]);
                        i += 1;
                    }
                    let mut param = String::new();
                    while i < b.len() && (b[i].is_ascii_digit() || (b[i] == '-' && param.is_empty())) {
                        param.push(b[i]);
                        i += 1;
                    }
                    if i < b.len() && b[i] == ' ' {
                        i += 1;
                    }
                    match word.as_str() {
                        "par" | "line" | "row" | "sect" | "page" => out.push('\n'),
                        "tab" | "cell" => out.push(' '),
                        "u" => {
                            if let Ok(v) = param.parse::<i32>() {
                                if let Some(c) = char::from_u32((v as i16 as u16) as u32) {
                                    out.push(c);
                                }
                                // caractère de repli qui suit \uN
                                if i + 3 < b.len() && b[i] == '\\' && b[i + 1] == '\'' {
                                    i += 4;
                                } else if i < b.len() {
                                    i += 1;
                                }
                            }
                        }
                        _ => {}
                    }
                } else if n == '\'' {
                    let h: String = b[i + 1..(i + 3).min(b.len())].iter().collect();
                    if let Ok(v) = u8::from_str_radix(&h, 16) {
                        out.push(v as char); // Windows-1252 ≈ Latin-1 pour les lettres accentuées
                    }
                    i += 3;
                } else {
                    if matches!(n, '\\' | '{' | '}') {
                        out.push(n);
                    } else if n == '~' {
                        out.push(' ');
                    }
                    i += 1;
                }
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    tidy_lines(&out)
}

/// Décode un texte brut : UTF-16 (avec BOM) ou UTF-8, avec repli Latin-1.
pub fn decode_text(data: &[u8]) -> String {
    if data.len() >= 2 && data[0] == 0xFF && data[1] == 0xFE {
        let units: Vec<u16> = data[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&units);
    }
    if data.len() >= 2 && data[0] == 0xFE && data[1] == 0xFF {
        let units: Vec<u16> = data[2..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&units);
    }
    let body = data.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(data);
    match std::str::from_utf8(body) {
        Ok(s) => s.to_string(),
        Err(_) => body.iter().map(|&b| b as char).collect(), // Windows-1252 approximé par Latin-1
    }
}

fn collapse_spaces(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_text_keeps_words_across_runs() {
        let xml = r#"<w:document><w:body><w:p><w:r><w:t>Micro</w:t></w:r><w:r><w:t xml:space="preserve">économie</w:t></w:r></w:p><w:p><w:r><w:t>TD&#160;3 &amp; corrigé</w:t></w:r></w:p></w:body></w:document>"#;
        assert_eq!(collapse_spaces(&xml_text(xml)).replace('\u{a0}', " "), "Microéconomie TD 3 & corrigé");
    }

    #[test]
    fn office_documents() {
        let docx = extract_from_bytes("docx", include_bytes!("../testdata/sample.docx")).unwrap();
        assert!(docx.text.starts_with("Élasticité-prix de la demande\nLigne 0"), "{}", docx.text);
        assert_eq!(docx.title.as_deref(), Some("TD3 Microéconomie"));

        let pptx = extract_from_bytes("pptx", include_bytes!("../testdata/sample.pptx")).unwrap();
        let first = pptx.text.find("Diapo deux").unwrap();
        let tenth = pptx.text.find("Diapo dix").unwrap();
        assert!(first < tenth, "les diapositives sont lues dans l'ordre : {}", pptx.text);

        let xlsx = extract_from_bytes("xlsx", include_bytes!("../testdata/sample.xlsx")).unwrap();
        assert!(xlsx.text.contains("Budget voyage Italie"), "{}", xlsx.text);

        let odt = extract_from_bytes("odt", include_bytes!("../testdata/sample.odt")).unwrap();
        assert!(odt.text.contains("Compte rendu association"), "{}", odt.text);
    }

    #[test]
    fn plain_html_rtf() {
        assert_eq!(extract_from_bytes("txt", "Relevé de compte".as_bytes()).unwrap().text, "Relevé de compte");
        let h = extract_from_bytes("html", b"<html><head><title>Billet de train</title><style>p{}</style></head><body><p>Paris &rarr; Lyon</p><script>x()</script></body></html>").unwrap();
        assert_eq!(h.title.as_deref(), Some("Billet de train"));
        assert!(h.text.contains("Paris") && !h.text.contains("x()") && !h.text.contains("p{}"));
        let r = rtf_text(r"{\rtf1\ansi{\fonttbl{\f0 Arial;}}{\*\generator Word;}\f0\fs24 Facture \'e9lectricit\'e9\par Octobre \u233?t\u233?}");
        assert_eq!(r, "Facture électricité\nOctobre été");
        assert_eq!(decode_text(&[0xFF, 0xFE, b'O', 0, b'K', 0]), "OK");
    }

    #[test]
    fn rejects_garbage() {
        assert!(extract_from_bytes("docx", b"not a zip").is_none());
        assert!(extract_from_bytes("exe", b"MZ").is_none());
    }
}
