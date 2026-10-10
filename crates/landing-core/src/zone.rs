//! Site d'origine d'un téléchargement.
//!
//! Sous Windows, les navigateurs attachent au fichier un flux de données alternatif
//! `nom.pdf:Zone.Identifier` (la « marque du Web ») :
//!
//! ```text
//! [ZoneTransfer]
//! ZoneId=3
//! ReferrerUrl=https://moodle.hec.fr/course/view.php?id=42
//! HostUrl=https://moodle.hec.fr/pluginfile.php/123/TD3.pdf
//! ```
//!
//! C'est le signal « même site → même dossier » du moteur, valable pour tous les
//! navigateurs sans extension. Ce module ne fait que l'analyse du texte ; la lecture
//! du flux se fait dans l'application.

/// Informations d'origine d'un fichier.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ZoneInfo {
    pub zone_id: Option<u32>,
    pub referrer_url: Option<String>,
    pub host_url: Option<String>,
}

impl ZoneInfo {
    /// Site de la page d'où vient le téléchargement (le plus parlant), sinon site du fichier.
    pub fn best_host(&self) -> Option<String> {
        self.referrer_host().or_else(|| self.file_host())
    }

    pub fn referrer_host(&self) -> Option<String> {
        self.referrer_url.as_deref().and_then(host_of)
    }

    pub fn file_host(&self) -> Option<String> {
        self.host_url.as_deref().and_then(host_of)
    }
}

/// Analyse le contenu d'un flux `Zone.Identifier`.
pub fn parse_zone_identifier(content: &str) -> ZoneInfo {
    let mut info = ZoneInfo::default();
    for line in content.lines() {
        let line = line.trim().trim_start_matches('\u{feff}');
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        match key.trim().to_ascii_lowercase().as_str() {
            "zoneid" => info.zone_id = value.parse().ok(),
            "referrerurl" => info.referrer_url = Some(value.to_string()),
            "hosturl" => info.host_url = Some(value.to_string()),
            _ => {}
        }
    }
    info
}

/// Nom d'hôte d'une URL, en minuscules et sans `www.`.
/// Gère `blob:https://site/...`. Renvoie `None` pour `about:`, `data:`, `file:`.
pub fn host_of(url: &str) -> Option<String> {
    let mut u = url.trim();
    if let Some(rest) = u.strip_prefix("blob:") {
        u = rest;
    }
    let (scheme, rest) = u.split_once("://")?;
    if !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https" | "ftp") {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    let host = if host_port.starts_with('[') {
        host_port.split(']').next()?.trim_start_matches('[')
    } else {
        host_port.split(':').next()?
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host).to_string();
    if host.is_empty() {
        None
    } else {
        Some(host)
    }
}

/// Suffixes à deux niveaux courants (`impots.gouv.fr` → marque `impots`).
const TWO_LEVEL_SUFFIXES: &[&str] = &[
    "gouv.fr", "co.uk", "org.uk", "ac.uk", "gov.uk", "com.au", "net.au", "co.nz", "co.jp", "com.br",
    "com.mx", "com.tr", "co.in", "com.cn", "com.sg", "co.za", "asso.fr", "nom.fr", "ac.be", "edu.au",
];

/// Domaine enregistrable : `factures.edf.fr` → `edf.fr`, `www.impots.gouv.fr` → `impots.gouv.fr`.
pub fn registrable_domain(host: &str) -> String {
    let labels: Vec<&str> = host.split('.').filter(|l| !l.is_empty()).collect();
    if labels.len() <= 2 {
        return labels.join(".");
    }
    let last_two = labels[labels.len() - 2..].join(".");
    let keep = if TWO_LEVEL_SUFFIXES.contains(&last_two.as_str()) { 3 } else { 2 };
    labels[labels.len().saturating_sub(keep)..].join(".")
}

/// « Marque » d'un site, pour nommer un fichier ou un dossier : `edf.fr` → `EDF`,
/// `moodle.hec.fr` → `HEC`, `ameli.fr` → `Ameli`.
pub fn brand_of(host: &str) -> Option<String> {
    let domain = registrable_domain(host);
    let label = domain.split('.').next()?.to_string();
    if label.is_empty() || label.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let label = label.replace('-', " ");
    if label.chars().count() <= 4 && !label.contains(' ') {
        Some(label.to_uppercase())
    } else {
        let mut chars = label.chars();
        let first = chars.next()?;
        Some(first.to_uppercase().collect::<String>() + chars.as_str())
    }
}

/// Paramètres d'URL sans valeur pour reconnaître une page (suivi, session, signatures).
const VOLATILE_PARAMS: &[&str] = &[
    "fbclid", "gclid", "msclkid", "ref", "ref_src", "session", "sessionid", "sid", "token", "access_token",
    "sig", "signature", "expires", "expiry", "t", "ts", "timestamp", "_", "cache", "v", "ver", "authuser",
    "usp", "dl", "download", "export", "inline", "response-content-disposition", "x-amz-date",
    "x-amz-signature", "x-amz-credential", "x-amz-expires", "x-amz-security-token", "se", "sp", "sv", "sr",
];

/// Clé de « page » : hôte + chemin + paramètres stables. `moodle.hec.fr/course/view.php?id=42`
/// distingue un cours d'un autre sur le même site. `None` pour une page d'accueil.
pub fn page_key(url: &str) -> Option<String> {
    let host = host_of(url)?;
    let after_scheme = url.trim().trim_start_matches("blob:").split_once("://")?.1;
    let path_and_query = after_scheme.find('/').map(|i| &after_scheme[i..]).unwrap_or("");
    let without_frag = path_and_query.split('#').next().unwrap_or("");
    let (path, query) = without_frag.split_once('?').unwrap_or((without_frag, ""));
    let path = path.trim_end_matches('/').to_lowercase();
    let mut params: Vec<String> = query
        .split('&')
        .filter_map(|kv| {
            let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
            let k = k.to_lowercase();
            let volatile = k.is_empty() || k.starts_with("utm_") || k.starts_with("x-amz-") || VOLATILE_PARAMS.contains(&k.as_str());
            (!volatile && v.len() <= 40).then(|| format!("{k}={v}"))
        })
        .collect();
    params.sort();
    if path.is_empty() && params.is_empty() {
        return None;
    }
    let q = if params.is_empty() { String::new() } else { format!("?{}", params.join("&")) };
    Some(format!("{host}{path}{q}"))
}

/// Clés de source d'un téléchargement, de la plus précise à la plus large :
/// `page:…` (page d'origine), `host:…` (site), `domain:…` (domaine).
pub fn source_keys(zone: &ZoneInfo) -> Vec<String> {
    let mut keys = Vec::new();
    if let Some(page) = zone.referrer_url.as_deref().and_then(page_key) {
        keys.push(format!("page:{page}"));
    }
    if let Some(host) = zone.best_host() {
        keys.extend(source_keys_for_host(&host));
    }
    keys
}

/// Clés de source quand on ne connaît que le site (historique ancien).
pub fn source_keys_for_host(host: &str) -> Vec<String> {
    let mut keys = vec![format!("host:{host}")];
    let domain = registrable_domain(host);
    if domain != host {
        keys.push(format!("domain:{domain}"));
    }
    keys
}

/// Messageries, transferts et stockages en ligne : tout y transite, quel que soit
/// le sujet. La source ne dit presque rien du dossier, on la compte peu.
const CARRIER_HOSTS: &[&str] = &[
    "mail.google.com", "mail.yahoo.com", "outlook.live.com", "outlook.office.com", "outlook.office365.com",
    "mail.proton.me", "webmail", "web.whatsapp.com", "web.telegram.org", "messenger.com", "discord.com",
    "cdn.discordapp.com", "media.discordapp.net", "teams.microsoft.com", "slack.com", "files.slack.com",
    "drive.google.com", "drive.usercontent.google.com", "docs.google.com", "onedrive.live.com",
    "1drv.ms", "dropbox.com", "dl.dropboxusercontent.com", "wetransfer.com", "we.tl", "icloud.com",
    "mail.ovh.net", "webmail.free.fr", "mail.orange.fr", "mail.sfr.fr", "laposte.net", "ymail.com",
    // Outils en ligne (conversion, compression, IA, création) : le fichier est à l'utilisateur, pas au site.
    "ilovepdf.com", "smallpdf.com", "pdf2go.com", "sejda.com", "convertio.co", "cloudconvert.com", "zamzar.com",
    "online-convert.com", "tinypng.com", "remove.bg", "photopea.com", "canva.com", "acrobat.adobe.com",
    "chatgpt.com", "chat.openai.com", "claude.ai", "gemini.google.com", "notion.so", "veed.io", "kapwing.com",
];
const CARRIER_DOMAINS: &[&str] = &["google.com", "yahoo.com", "live.com", "office.com", "office365.com", "googleusercontent.com", "whatsapp.com", "discordapp.com", "dropboxusercontent.com"];

/// Vrai pour une messagerie, un transfert ou un stockage en ligne (clé de source ou hôte).
pub fn is_carrier(key: &str) -> bool {
    let value = key.split_once(':').map(|(_, v)| v).unwrap_or(key);
    let host = value.split('/').next().unwrap_or(value);
    if key.starts_with("domain:") {
        return CARRIER_DOMAINS.contains(&host);
    }
    CARRIER_HOSTS.iter().any(|c| host == *c || host.ends_with(&format!(".{c}")) || host.starts_with("webmail."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_chrome_zone_identifier() {
        let z = parse_zone_identifier(
            "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https://moodle.hec.fr/course/view.php?id=42\r\nHostUrl=https://cdn.hec.fr/TD3.pdf\r\n",
        );
        assert_eq!(z.zone_id, Some(3));
        assert_eq!(z.best_host().as_deref(), Some("moodle.hec.fr"));
        assert_eq!(z.file_host().as_deref(), Some("cdn.hec.fr"));
    }

    #[test]
    fn parses_firefox_minimal() {
        let z = parse_zone_identifier("[ZoneTransfer]\nZoneId=3\n");
        assert_eq!(z.zone_id, Some(3));
        assert_eq!(z.best_host(), None);
    }

    #[test]
    fn host_extraction() {
        assert_eq!(host_of("https://www.EDF.fr/facture?x=1").as_deref(), Some("edf.fr"));
        assert_eq!(host_of("blob:https://drive.google.com/abc").as_deref(), Some("drive.google.com"));
        assert_eq!(host_of("https://user:pw@site.com:8443/a").as_deref(), Some("site.com"));
        assert_eq!(host_of("about:internet"), None);
        assert_eq!(host_of("data:application/pdf;base64,xx"), None);
    }

    #[test]
    fn pages_and_sources() {
        assert_eq!(page_key("https://moodle.hec.fr/course/view.php?id=42&utm_source=x#top").as_deref(), Some("moodle.hec.fr/course/view.php?id=42"));
        assert_eq!(page_key("https://www.edf.fr/"), None);
        assert_eq!(page_key("https://site.com/a/?token=abc&b=2&a=1").as_deref(), Some("site.com/a?a=1&b=2"));
        let z = parse_zone_identifier("ZoneId=3\nReferrerUrl=https://moodle.hec.fr/course/view.php?id=42\nHostUrl=https://moodle.hec.fr/pluginfile.php/9/TD3.pdf");
        assert_eq!(
            source_keys(&z),
            vec!["page:moodle.hec.fr/course/view.php?id=42", "host:moodle.hec.fr", "domain:hec.fr"]
        );
        assert_eq!(source_keys_for_host("edf.fr"), vec!["host:edf.fr"]);
    }

    #[test]
    fn brands() {
        assert_eq!(brand_of("factures.edf.fr").as_deref(), Some("EDF"));
        assert_eq!(brand_of("moodle.hec.fr").as_deref(), Some("HEC"));
        assert_eq!(brand_of("www.impots.gouv.fr").as_deref(), Some("Impots"));
        assert_eq!(brand_of("ameli.fr").as_deref(), Some("Ameli"));
        assert_eq!(registrable_domain("a.b.co.uk"), "b.co.uk");
    }
}
