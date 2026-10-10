//! Détection locale des fichiers sensibles.
//!
//! Promesse produit : *tes documents sensibles ne quittent jamais ton PC*. Tout se
//! fait ici, sans réseau et sans IA : mots-clés du nom de fichier et motifs vérifiés
//! par somme de contrôle dans le texte (IBAN, numéro de sécurité sociale, carte
//! bancaire). Un fichier marqué sensible n'est jamais envoyé à l'IA : il est nommé
//! uniquement à partir de ses métadonnées.
//!
//! On préfère un faux positif (un fichier anodin nommé sans IA) à un faux négatif.

use crate::text::fold;

/// Raison pour laquelle un fichier est considéré comme sensible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SensitiveReason {
    /// Le nom contient un mot-clé (`passeport`, `rib`, `bulletin de salaire`…).
    NameKeyword(String),
    /// L'en-tête du document l'annonce (« Carte nationale d'identité », « Bulletin de paie »…).
    ContentKeyword(String),
    /// Bande lisible par machine d'un passeport ou d'une carte d'identité (`P<FRA…`).
    IdDocument,
    Iban,
    SocialSecurityNumber,
    PaymentCard,
}

impl SensitiveReason {
    pub fn id(&self) -> &'static str {
        match self {
            SensitiveReason::NameKeyword(_) | SensitiveReason::ContentKeyword(_) => "keyword",
            SensitiveReason::IdDocument => "id",
            SensitiveReason::Iban => "iban",
            SensitiveReason::SocialSecurityNumber => "nir",
            SensitiveReason::PaymentCard => "card",
        }
    }
}

/// Expressions (sans accents, minuscules) qui signalent un document sensible.
const KEYWORDS: &[&str] = &[
    "passeport", "passport", "carte d'identite", "carte identite", "piece d'identite", "piece identite",
    "cni", "id card", "identity card", "titre de sejour", "permis de conduire", "driving licence",
    "driver license", "rib", "iban", "releve d'identite bancaire", "releve de compte", "releve bancaire",
    "releve de banque", "bank statement", "bulletin de salaire", "bulletin de paie", "fiche de paie",
    "fiche de salaire", "payslip", "pay slip", "avis d'imposition", "avis d imposition",
    "declaration de revenus", "impot sur le revenu", "tax return", "carte vitale",
    "attestation de securite sociale", "attestation de droits", "ordonnance", "compte rendu medical",
    "dossier medical", "resultats d'analyses", "analyses de sang", "acte de naissance", "livret de famille",
    "casier judiciaire", "contrat de travail", "mot de passe", "password", "identifiants", "credentials",
    "copie integrale", "naissance", "extrait d'acte", "domiciliation bancaire", "coordonnees bancaires",
    "bank details", "photo d'identite", "photo identite", "photoid", "photo id",
];

/// Titres de documents sensibles cherchés dans le début du texte (une photo de carte
/// d'identité lue par OCR, un bulletin de paie sans nom explicite…). Liste plus
/// stricte que pour les noms : un article peut parler de « passeport » sans en être un.
const CONTENT_TITLES: &[&str] = &[
    "carte nationale d'identite", "national identity card", "titre de sejour", "residence permit",
    "permis de conduire", "bulletin de salaire", "bulletin de paie", "fiche de paie",
    "releve d'identite bancaire", "avis d'impot sur le revenu", "avis d'imposition",
    "attestation de droits a l'assurance maladie", "attestation de securite sociale",
    "copie integrale d'acte de naissance", "extrait d'acte de naissance", "acte de naissance",
];

/// Début de texte examiné pour les titres sensibles.
const HEAD_CHARS: usize = 1500;

/// Bande MRZ d'un passeport (`P<FRA…`) ou d'une carte d'identité (`IDFRA…`, `I<FRA…`).
fn has_mrz(text: &str) -> bool {
    text.lines().any(|l| {
        let l: String = l.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_uppercase();
        let chevrons = l.chars().filter(|&c| c == '<').count();
        (28..=46).contains(&l.len())
            && chevrons >= 5
            && l.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '<')
            && (l.starts_with("P<") || l.starts_with("ID") || l.starts_with("I<") || l.starts_with("IR"))
    })
}

/// Titre sensible ou bande MRZ dans le texte d'un document.
pub fn content_marker(text: &str) -> Option<SensitiveReason> {
    if has_mrz(text) {
        return Some(SensitiveReason::IdDocument);
    }
    let head: String = text.chars().take(HEAD_CHARS).collect();
    let norm: String = fold(&head).chars().map(|c| if c.is_alphanumeric() || c == '\'' { c } else { ' ' }).collect();
    let padded = format!(" {} ", norm.split_whitespace().collect::<Vec<_>>().join(" "));
    CONTENT_TITLES.iter().find(|k| padded.contains(&format!(" {k} "))).map(|k| SensitiveReason::ContentKeyword(k.to_string()))
}

/// Cherche un mot-clé sensible dans un nom de fichier.
pub fn keyword_in_name(file_name: &str) -> Option<String> {
    // Normalise : minuscules, sans accents, séparateurs → espaces.
    let norm: String = fold(file_name)
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '\'' { c } else { ' ' })
        .collect();
    let padded = format!(" {} ", norm.split_whitespace().collect::<Vec<_>>().join(" "));
    // Aussi mots collés en camelCase ou à des chiffres (« photoidVF », « RIB2026 »).
    let split = format!(" {} ", crate::text::split_words(file_name).iter().map(|w| fold(w)).collect::<Vec<_>>().join(" "));
    KEYWORDS
        .iter()
        .find(|k| padded.contains(&format!(" {k} ")) || split.contains(&format!(" {k} ")))
        .map(|k| k.to_string())
}

/// Validation IBAN (ISO 13616, modulo 97).
pub fn is_valid_iban(candidate: &str) -> bool {
    let s: String = candidate.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_uppercase();
    if s.len() < 15 || s.len() > 34 || !s.chars().all(|c| c.is_ascii_alphanumeric()) {
        return false;
    }
    let b = s.as_bytes();
    if !(b[0].is_ascii_uppercase() && b[1].is_ascii_uppercase() && b[2].is_ascii_digit() && b[3].is_ascii_digit()) {
        return false;
    }
    let rearranged = s[4..].chars().chain(s[..4].chars());
    let mut rem: u32 = 0;
    for c in rearranged {
        let v = if c.is_ascii_digit() { c as u32 - '0' as u32 } else { c as u32 - 'A' as u32 + 10 };
        rem = if v >= 10 { (rem * 100 + v) % 97 } else { (rem * 10 + v) % 97 };
    }
    rem == 1
}

/// Validation d'un numéro de sécurité sociale français (NIR, 13 chiffres + clé de 2).
/// Gère la Corse (`2A` → 19, `2B` → 18 pour le calcul de la clé).
pub fn is_valid_nir(candidate: &str) -> bool {
    let s: String = candidate.chars().filter(|c| !c.is_whitespace() && *c != '.' && *c != '-').collect();
    if s.len() != 15 {
        return false;
    }
    let upper = s.to_ascii_uppercase();
    let (body, key) = upper.split_at(13);
    let first = body.as_bytes()[0];
    if !matches!(first, b'1' | b'2' | b'3' | b'4' | b'7' | b'8') {
        return false;
    }
    let numeric_body = if &body[5..7] == "2A" {
        format!("{}19{}", &body[..5], &body[7..])
    } else if &body[5..7] == "2B" {
        format!("{}18{}", &body[..5], &body[7..])
    } else {
        body.to_string()
    };
    if !numeric_body.chars().all(|c| c.is_ascii_digit()) || !key.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    let month: u32 = numeric_body[3..5].parse().unwrap_or(0);
    if !((1..=12).contains(&month) || (20..=42).contains(&month) || (50..=99).contains(&month)) {
        return false;
    }
    let n: u64 = match numeric_body.parse() {
        Ok(n) => n,
        Err(_) => return false,
    };
    let k: u64 = key.parse().unwrap_or(999);
    97 - (n % 97) == k
}

/// Algorithme de Luhn (cartes bancaires).
pub fn luhn_ok(digits: &str) -> bool {
    let mut sum = 0;
    let mut double = false;
    for c in digits.chars().rev() {
        let Some(mut d) = c.to_digit(10) else { return false };
        if double {
            d *= 2;
            if d > 9 {
                d -= 9;
            }
        }
        sum += d;
        double = !double;
    }
    sum % 10 == 0
}

/// Numéro de carte plausible : 15 (Amex) ou 16 chiffres, préfixe de réseau connu, Luhn valide.
fn is_card_number(digits: &str) -> bool {
    let ok_len = match digits.len() {
        15 => digits.starts_with("34") || digits.starts_with("37"),
        16 => matches!(digits.as_bytes()[0], b'4' | b'5' | b'2' | b'6'),
        _ => false,
    };
    ok_len && !digits.chars().all(|c| c == digits.as_bytes()[0] as char) && luhn_ok(digits)
}

/// Cherche un motif sensible vérifié dans un texte (extrait du document).
///
/// Le texte est découpé en groupes alphanumériques (`FR76`, `3000`, `6000`…) ; on
/// recolle ensuite les groupes consécutifs pour reconstituer les numéros écrits
/// avec des espaces, des points ou des tirets.
pub fn scan_text(text: &str) -> Option<SensitiveReason> {
    let groups: Vec<String> = text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|g| !g.is_empty())
        .map(|g| g.to_ascii_uppercase())
        .collect();
    for i in 0..groups.len() {
        let g = groups[i].as_bytes();
        // IBAN : 2 lettres + 2 chiffres en tête de groupe, puis groupes alphanumériques.
        if g.len() >= 4 && g[0].is_ascii_uppercase() && g[1].is_ascii_uppercase() && g[2].is_ascii_digit() && g[3].is_ascii_digit() {
            let mut acc = String::new();
            for grp in groups.iter().skip(i).take(12) {
                acc.push_str(grp);
                if acc.len() > 34 {
                    break;
                }
                if acc.len() >= 15 && is_valid_iban(&acc) {
                    return Some(SensitiveReason::Iban);
                }
            }
        }
        // NIR et cartes : groupes de chiffres consécutifs (2A/2B autorisés pour la Corse).
        if groups[i].chars().all(|c| c.is_ascii_digit()) {
            let mut acc = String::new();
            for grp in groups.iter().skip(i).take(10) {
                let corsica = grp == "2A" || grp == "2B";
                if !(grp.chars().all(|c| c.is_ascii_digit()) || corsica) {
                    break;
                }
                acc.push_str(grp);
                if acc.len() > 19 {
                    break;
                }
                if acc.len() == 15 && is_valid_nir(&acc) {
                    return Some(SensitiveReason::SocialSecurityNumber);
                }
                if (acc.len() == 15 || acc.len() == 16) && acc.chars().all(|c| c.is_ascii_digit()) && is_card_number(&acc) {
                    return Some(SensitiveReason::PaymentCard);
                }
            }
        }
    }
    None
}

/// Verdict complet : nom de fichier puis, si fourni, extrait du contenu.
pub fn assess(file_name: &str, text_excerpt: Option<&str>) -> Option<SensitiveReason> {
    if let Some(k) = keyword_in_name(file_name) {
        return Some(SensitiveReason::NameKeyword(k));
    }
    let text = text_excerpt?;
    scan_text(text).or_else(|| content_marker(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keywords() {
        assert_eq!(keyword_in_name("Passeport_Jean.pdf").as_deref(), Some("passeport"));
        assert_eq!(keyword_in_name("RIB - Banque.pdf").as_deref(), Some("rib"));
        assert_eq!(keyword_in_name("Bulletin_de_salaire_2026-09.pdf").as_deref(), Some("bulletin de salaire"));
        assert_eq!(keyword_in_name("Carte d’identité recto.jpg").as_deref(), Some("carte d'identite"));
        assert_eq!(keyword_in_name("Ribambelle.pdf"), None);
        assert!(keyword_in_name("COPIE_INTEGRALE_NAISSANCE_5916699.pdf").is_some());
        assert!(keyword_in_name("22an0103_annexe_11_-_domiciliation_bancaire (2).pdf").is_some());
        assert!(keyword_in_name("photoidVF (1) (1).jpg").is_some());
        assert!(keyword_in_name("RIB2026.pdf").is_some());
        assert_eq!(keyword_in_name("TD3 microéconomie.pdf"), None);
    }

    #[test]
    fn iban() {
        assert!(is_valid_iban("FR76 3000 6000 0112 3456 7890 189"));
        assert!(is_valid_iban("DE89370400440532013000"));
        assert!(!is_valid_iban("FR76 3000 6000 0112 3456 7890 188"));
        assert_eq!(
            scan_text("Veuillez virer sur FR76 3000 6000 0112 3456 7890 189 avant le 5."),
            Some(SensitiveReason::Iban)
        );
    }

    #[test]
    fn nir() {
        // Exemple pédagogique classique : 1 85 05 78 006 084 + clé.
        let body = 1_850_578_006_084u64;
        let key = 97 - body % 97;
        let nir = format!("1 85 05 78 006 084 {key:02}");
        assert!(is_valid_nir(&nir));
        assert_eq!(scan_text(&format!("N° SS : {nir}")), Some(SensitiveReason::SocialSecurityNumber));
        assert!(!is_valid_nir("1 85 05 78 006 084 00"));
    }

    #[test]
    fn cards() {
        assert!(luhn_ok("4539578763621486"));
        assert_eq!(scan_text("Carte 4539 5787 6362 1486 exp 12/28"), Some(SensitiveReason::PaymentCard));
        assert_eq!(scan_text("Commande 1234 5678 9012 3456"), None);
        assert_eq!(scan_text("Tél. 06 12 34 56 78, facture 2026-0042"), None);
    }

    #[test]
    fn identity_documents_read_by_ocr() {
        let passport = "PASSEPORT\nRÉPUBLIQUE FRANÇAISE\nP<FRADUPONT<<JEAN<<<<<<<<<<<<<<<<<<<<<<<<<<<\n12AB345678FRA9001011M3001017<<<<<<<<<<<<<<02";
        assert_eq!(assess("IMG_20261011_0812.jpg", Some(passport)), Some(SensitiveReason::IdDocument));
        let cni = "RÉPUBLIQUE FRANÇAISE\nCARTE NATIONALE D'IDENTITÉ\nNom : DUPONT";
        assert_eq!(assess("WhatsApp Image 2026-10-11.jpeg", Some(cni)), Some(SensitiveReason::ContentKeyword("carte nationale d'identite".into())));
        let paie = "ACME SAS\nBULLETIN DE PAIE\nPériode du 01/09/2026 au 30/09/2026";
        assert!(matches!(assess("document.pdf", Some(paie)), Some(SensitiveReason::ContentKeyword(_))));
        // Un article qui parle de passeports n'en est pas un.
        let article = "Voyager au Japon : pensez à vérifier la validité de votre passeport avant le départ.";
        assert_eq!(assess("guide-japon.pdf", Some(article)), None);
        // Des chevrons dans un texte ordinaire ne font pas une bande MRZ.
        assert_eq!(assess("code.txt", Some("Vec<Vec<String>> et HashMap<String, Vec<u8>>")), None);
    }

    #[test]
    fn assess_combines() {
        assert!(matches!(assess("passport.jpg", None), Some(SensitiveReason::NameKeyword(_))));
        assert_eq!(assess("Facture EDF.pdf", Some("Montant 42,10 €")), None);
    }
}
