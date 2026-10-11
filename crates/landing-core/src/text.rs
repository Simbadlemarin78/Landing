//! Normalisation de texte : minuscules sans accents, découpage en mots, racines légères.
//!
//! Tout le moteur compare des « jetons » : `"Facture_EDF-Octobre2026.pdf"` donne
//! `["facture", "edf", "octobre", "2026"]`, puis les racines `["factur", "edf", "octobr", "2026"]`.

/// Passe en minuscules et retire les accents (français et latin courant).
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'à' | 'â' | 'ä' | 'á' | 'ã' | 'å' | 'À' | 'Â' | 'Ä' | 'Á' | 'Ã' | 'Å' => out.push('a'),
            'ç' | 'Ç' => out.push('c'),
            'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' | 'Ë' => out.push('e'),
            'î' | 'ï' | 'í' | 'ì' | 'Î' | 'Ï' | 'Í' | 'Ì' => out.push('i'),
            'ô' | 'ö' | 'ó' | 'ò' | 'õ' | 'ø' | 'Ô' | 'Ö' | 'Ó' | 'Ò' | 'Õ' | 'Ø' => out.push('o'),
            'û' | 'ü' | 'ú' | 'ù' | 'Û' | 'Ü' | 'Ú' | 'Ù' => out.push('u'),
            'ÿ' | 'ý' | 'Ÿ' | 'Ý' => out.push('y'),
            'ñ' | 'Ñ' => out.push('n'),
            'œ' | 'Œ' => out.push_str("oe"),
            'æ' | 'Æ' => out.push_str("ae"),
            'ß' => out.push_str("ss"),
            '’' | '‘' | '`' | '´' => out.push('\''),
            _ => {
                for l in c.to_lowercase() {
                    out.push(l);
                }
            }
        }
    }
    out
}

/// Mots vides (français et anglais) et bruit fréquent dans les noms de fichiers.
const STOPWORDS: &[&str] = &[
    // français
    "le", "la", "les", "un", "une", "des", "de", "du", "et", "ou", "en", "au", "aux", "pour", "par",
    "sur", "avec", "sans", "dans", "ce", "ces", "cet", "cette", "mon", "ma", "mes", "ton", "ta",
    "tes", "son", "sa", "ses", "notre", "nos", "votre", "vos", "leur", "leurs", "qui", "que", "est",
    "copie", "nouveau", "nouvelle", "fichier", "telechargement", "sans", "titre", "version", "vf",
    "vff", "def", "definitif", "final", "finale",
    // anglais
    "the", "of", "and", "or", "to", "for", "in", "on", "at", "by", "with", "an", "is", "my", "your",
    "copy", "new", "file", "download", "downloaded", "untitled", "draft", "v1", "v2", "v3",
    // bruit technique
    "img", "dsc", "dscn", "pxl", "vid", "wa", "scan", "pdf", "doc", "docx", "jpg", "jpeg", "png",
    "tmp", "temp", "export", "compressed", "compresse", "optimized", "optimise", "reduced", "small", "web",
    "fr", "en", "eng", "fra", "hd", "print", "online",
];

/// Vrai si le jeton est un mot vide.
pub fn is_stopword(token: &str) -> bool {
    STOPWORDS.contains(&token)
}

/// Vrai si le jeton ressemble à un identifiant technique sans valeur sémantique
/// (hash hexadécimal, horodatage Unix, longue suite de chiffres hors année).
pub fn is_noise(token: &str) -> bool {
    let len = token.chars().count();
    if len < 2 {
        return true;
    }
    let all_digits = token.chars().all(|c| c.is_ascii_digit());
    if all_digits {
        return !is_year(token);
    }
    // Hash / identifiant : long, alphanumérique, mélange chiffres + lettres a-f uniquement.
    if len >= 8 {
        let hexish = token.chars().all(|c| c.is_ascii_hexdigit());
        let has_digit = token.chars().any(|c| c.is_ascii_digit());
        let has_alpha = token.chars().any(|c| c.is_ascii_alphabetic());
        if hexish && has_digit && has_alpha {
            return true;
        }
        // Très long et chiffres majoritaires (ex. "a83k2938s0d9f8") : identifiant.
        let digits = token.chars().filter(|c| c.is_ascii_digit()).count();
        if len >= 12 && digits * 2 >= len {
            return true;
        }
    }
    false
}

/// Année plausible pour un document (1950-2099).
pub fn is_year(token: &str) -> bool {
    token.len() == 4
        && token.chars().all(|c| c.is_ascii_digit())
        && matches!(token.parse::<u32>(), Ok(y) if (1950..=2099).contains(&y))
}

/// Découpe un texte en mots bruts (sans filtrage), en gérant le camelCase et les
/// transitions lettres/chiffres : `"FactureEDF2026"` → `["Facture", "EDF", "2026"]`.
pub fn split_words(s: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = s.chars().collect();
    for i in 0..chars.len() {
        let c = chars[i];
        if !c.is_alphanumeric() {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
            continue;
        }
        if let Some(&prev) = cur.chars().last().as_ref() {
            let boundary =
                // lettre ↔ chiffre
                (prev.is_alphabetic() && c.is_ascii_digit())
                || (prev.is_ascii_digit() && c.is_alphabetic())
                // camelCase : "factureEdf"
                || (prev.is_lowercase() && c.is_uppercase())
                // fin d'acronyme : "EDFFacture" → "EDF" + "Facture"
                || (prev.is_uppercase()
                    && c.is_uppercase()
                    && chars.get(i + 1).map(|n| n.is_lowercase()).unwrap_or(false)
                    && cur.chars().count() >= 2);
            if boundary {
                words.push(std::mem::take(&mut cur));
            }
        }
        cur.push(c);
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

/// Vrai si un bloc (séparé par la ponctuation) est un identifiant aléatoire :
/// `9f8a7b6c5d4e`, `a83kd9s0d9f8`, `1696943023123`. On l'écarte *avant* de le
/// découper, sinon ses morceaux (`kd`, `83`…) pollueraient les jetons.
pub fn is_noise_chunk(chunk: &str) -> bool {
    let alnum: Vec<char> = chunk.chars().filter(|c| c.is_alphanumeric()).collect();
    let len = alnum.len();
    if len < 8 {
        return false;
    }
    let digits = alnum.iter().filter(|c| c.is_ascii_digit()).count();
    let alpha = len - digits;
    if digits == len {
        // Longue suite de chiffres : horodatage ou référence technique (≥ 10 chiffres).
        return len >= 10 && !chunk.contains('-');
    }
    if alnum.iter().all(|c| c.is_ascii_hexdigit()) && digits > 0 && alpha > 0 {
        return true;
    }
    let mut transitions = 0;
    for w in alnum.windows(2) {
        if w[0].is_ascii_digit() != w[1].is_ascii_digit() {
            transitions += 1;
        }
    }
    transitions >= 4 && digits >= 3
}

/// Jetons significatifs d'un texte : minuscules, sans accents, sans mots vides ni bruit.
pub fn tokens(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|chunk| !chunk.is_empty() && !is_noise_chunk(chunk))
        .flat_map(split_words)
        .map(|w| fold(&w))
        .filter(|t| !is_stopword(t) && !is_noise(t))
        .collect()
}

/// Racine légère, identique des deux côtés de la comparaison :
/// `factures`/`facture` → `factur`, `releves` → `relev`, `cours` → `cour`.
pub fn stem(token: &str) -> String {
    let mut t: String = token.to_string();
    if t.chars().all(|c| c.is_ascii_digit()) {
        return t;
    }
    for suffix in ["ements", "ement", "ations", "ation", "ments", "ment"] {
        if t.len() > suffix.len() + 3 && t.ends_with(suffix) {
            t.truncate(t.len() - suffix.len());
            return t;
        }
    }
    if t.len() > 3 && (t.ends_with('s') || t.ends_with('x')) {
        t.pop();
    }
    if t.len() > 3 && t.ends_with('e') {
        t.pop();
    }
    t
}

/// Jetons puis racines, dédoublonnés en conservant l'ordre.
pub fn stems(s: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in tokens(s) {
        let st = stem(&t);
        if !out.contains(&st) {
            out.push(st);
        }
    }
    out
}

/// Mots d'un nom de fichier qui disent d'où vient le fichier (appareil, application),
/// pas de quoi il parle : `WhatsApp Image`, `IMG`, `Screenshot`, `Capture d'écran`.
const DEVICE_WORDS: &[&str] = &[
    "whatsapp", "whats", "what", "app", "img", "image", "photo", "pxl", "dcim", "vid", "screenshot", "screen",
    "capture", "ecran", "camscanner", "scanner", "snapchat", "snap", "telegram", "messenger", "instagram",
    "facebook", "ptt", "signal", "drive", "onedrive", "dropbox", "wetransfer", "icloud", "page",
];

/// Mot d'appareil ou d'application (`WhatsApp`, `IMG`, `Capture`…), sans accents ni majuscules exigés.
pub fn is_device_word(word: &str) -> bool {
    let st = stem(&fold(word));
    DEVICE_WORDS.iter().any(|w| stem(w) == st)
}

/// Poids d'un mot du nom de fichier pour comparer avec les dossiers : les mots
/// d'appareil et les années pèsent peu, les mots de sujet pèsent pleinement.
pub fn name_term_weight(stem_: &str) -> f32 {
    if is_year(stem_) {
        0.35
    } else if DEVICE_WORDS.iter().any(|w| stem(w) == stem_) || crate::naming::is_generic_word_stem(stem_) {
        0.2
    } else {
        1.0
    }
}

/// Met la première lettre en majuscule.
pub fn capitalize_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(f) => f.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// Mots trop courants dans un texte suivi pour distinguer un sujet (en plus de [`STOPWORDS`]).
const CONTENT_STOPWORDS: &[&str] = &[
    // français
    "alors", "ainsi", "aussi", "autre", "autres", "avant", "apres", "avoir", "bien", "car", "cela", "celle",
    "celles", "celui", "ceux", "chaque", "chez", "comme", "comment", "dans", "deja", "depuis", "donc", "dont",
    "elle", "elles", "encore", "entre", "etre", "etait", "etaient", "ete", "fait", "faire", "faut", "fois",
    "ici", "ils", "jour", "jusqu", "leur", "lors", "lorsque", "mais", "meme", "memes", "moins", "non", "nous",
    "par", "parce", "partir", "pas", "peu", "peut", "peuvent", "plus", "plusieurs", "pour", "pourquoi",
    "quand", "quel", "quelle", "quelles", "quels", "quelque", "quelques", "qu", "rien", "sans", "selon",
    "sera", "seront", "ses", "seulement", "sinon", "soit", "sont", "sous", "suis", "sur", "tant", "tous",
    "tout", "toute", "toutes", "tres", "trop", "une", "vers", "voici", "voila", "vous", "afin", "aux",
    "avec", "ont", "son", "ses", "ces", "cet", "cette", "est", "sa", "lui", "eux", "ici", "oui", "dit",
    "dire", "page", "pages", "voir", "cas", "point", "points", "partie", "parties", "exemple", "ex",
    "suivant", "suivante", "ci", "dessous", "dessus", "premier", "premiere", "deux", "trois", "quatre",
    "cinq", "six", "sept", "huit", "neuf", "dix", "egalement", "notamment", "toujours", "jamais", "peuvent",
    "doit", "doivent", "avons", "avez", "sommes", "etes", "nos", "vos", "mes", "tes", "notre", "votre",
    "www", "http", "https", "com", "html", "pdf",
    // anglais
    "about", "after", "all", "also", "any", "are", "because", "been", "before", "being", "between", "both",
    "but", "can", "could", "did", "does", "doing", "down", "each", "few", "from", "further", "had", "has",
    "have", "having", "her", "here", "hers", "him", "his", "how", "into", "its", "just", "more", "most",
    "not", "now", "only", "other", "our", "out", "over", "own", "same", "she", "should", "some", "such",
    "than", "that", "their", "them", "then", "there", "these", "they", "this", "those", "through", "too",
    "under", "until", "very", "was", "were", "what", "when", "where", "which", "while", "who", "whom",
    "why", "will", "would", "you", "yours", "page", "see", "one", "two", "three", "may", "use", "used",
    "using", "per", "via", "etc",
];

/// Mot-clé d'un contenu : racine (pour comparer), forme lisible (pour expliquer), poids.
#[derive(Debug, Clone, PartialEq)]
pub struct Keyword {
    pub stem: String,
    pub word: String,
    pub weight: f32,
}

/// Mots-clés d'un texte : les termes les plus fréquents hors mots courants, pondérés
/// (1 + ln fréquence), normalisés à 1 pour le premier. Ne garde que le début du texte.
pub fn keywords(text: &str, max_terms: usize) -> Vec<Keyword> {
    use std::collections::HashMap;
    let head: String = text.chars().take(60_000).collect();
    let mut counts: HashMap<String, (u32, String)> = HashMap::new();
    for chunk in head.split(|c: char| !c.is_alphanumeric()) {
        if chunk.is_empty() || is_noise_chunk(chunk) {
            continue;
        }
        for w in split_words(chunk) {
            let f = fold(&w);
            if f.chars().count() < 3 || f.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            if is_stopword(&f) || CONTENT_STOPWORDS.contains(&f.as_str()) || is_noise(&f) {
                continue;
            }
            let entry = counts.entry(stem(&f)).or_insert((0, w.to_lowercase()));
            entry.0 += 1;
        }
    }
    let mut list: Vec<Keyword> = counts
        .into_iter()
        .map(|(stem, (n, word))| Keyword { stem, word, weight: 1.0 + (n as f32).ln() })
        .collect();
    list.sort_by(|a, b| b.weight.partial_cmp(&a.weight).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.stem.cmp(&b.stem)));
    list.truncate(max_terms);
    if let Some(max) = list.first().map(|k| k.weight) {
        for k in &mut list {
            k.weight /= max;
        }
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fold_removes_accents() {
        assert_eq!(fold("Relevé Électricité Œuvre"), "releve electricite oeuvre");
        assert_eq!(fold("Capture d’écran"), "capture d'ecran");
    }

    #[test]
    fn split_handles_camel_and_digits() {
        assert_eq!(split_words("FactureEDF2026"), vec!["Facture", "EDF", "2026"]);
        assert_eq!(split_words("EDFFacture_oct"), vec!["EDF", "Facture", "oct"]);
        assert_eq!(split_words("td3-micro"), vec!["td", "3", "micro"]);
        assert_eq!(split_words("DM ANGLAIS VF"), vec!["DM", "ANGLAIS", "VF"]);
    }

    #[test]
    fn tokens_drop_noise_and_stopwords() {
        assert_eq!(
            tokens("Copie de Facture_EDF octobre 2026 (1) 9f8a7b6c5d4e.pdf"),
            vec!["facture", "edf", "octobre", "2026"]
        );
        assert_eq!(tokens("IMG_20240311_142233"), Vec::<String>::new());
        assert_eq!(tokens("DM ANGLAIS VF"), vec!["dm", "anglais"]);
        assert_eq!(tokens("rapport a83kd9s0d9f8 final"), vec!["rapport"]);
        assert_eq!(tokens("TD3 microéconomie"), vec!["td", "microeconomie"]);
    }

    #[test]
    fn stems_match_plurals() {
        assert_eq!(stem("factures"), stem("facture"));
        assert_eq!(stem("releves"), stem("releve"));
        assert_eq!(stem("cours"), "cour");
        assert_eq!(stem("2026"), "2026");
        assert_eq!(stem("documents"), stem("document"));
    }

    #[test]
    fn content_keywords() {
        let text = "Microéconomie — TD 3. L'élasticité-prix de la demande mesure la sensibilité de la demande. \
                    La demande et l'offre déterminent l'équilibre. Exercice : calculer l'élasticité. www.hec.fr";
        let k = keywords(text, 5);
        assert_eq!(k[0].stem, stem("demande"));
        assert_eq!(k[0].weight, 1.0);
        assert!(k.iter().any(|x| x.stem == stem("elasticite") && x.word == "élasticité"));
        assert!(!k.iter().any(|x| x.word == "www" || x.word == "la" || x.word == "td"));
        assert!(keywords("", 5).is_empty());
    }

    #[test]
    fn noise_detection() {
        assert!(is_noise("1696943023"));
        assert!(is_noise("9f8a7b6c5d4e"));
        assert!(!is_noise("2026"));
        assert!(!is_noise("edf"));
        assert!(is_noise("x"));
    }
}
