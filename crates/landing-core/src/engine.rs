//! Moteur de suggestion de dossiers, 100 % local.
//!
//! Pour chaque dossier candidat, on additionne des indices indépendants :
//!
//! | Indice                      | Source                                                        | Poids |
//! |-----------------------------|---------------------------------------------------------------|-------|
//! | Même source                 | historique : fichiers de cette page / ce site rangés ici      | 6,0   |
//! | Contenu des dossiers        | le texte du fichier ressemble aux documents du dossier        | 4,0   |
//! | Choix passés (nom)          | historique : fichiers aux noms proches rangés ici             | 3,0   |
//! | Ressemblance du nom         | nom du dossier, de ses parents, noms de ses fichiers          | 3,0   |
//! | Contenu ↔ dossier           | les mots du texte apparaissent dans le nom du dossier         | 3,0   |
//! | Choix passés (contenu)      | historique : fichiers au contenu proche rangés ici            | 2,5   |
//! | Type de fichier             | « Photos » pour une image, dossier plein de PDF…               | 0,9   |
//! | Extension (historique)      | les .xlsx vont souvent ici                                    | 0,8   |
//! | Usage                       | dossier choisi souvent / récemment                            | ≤ 0,9 |
//!
//! La source pèse le plus : un seul rangement depuis une page suffit pour que le
//! prochain fichier de cette page propose le même dossier en premier. Les mots rares
//! pèsent plus que les mots courants (pondération IDF). Chaque suggestion garde ses
//! raisons, affichées à l'utilisateur.
//!
//! Aucun appel réseau : c'est instantané, gratuit, et ni l'arborescence ni le contenu
//! des fichiers ne quittent le PC.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::kind::FileKind;
use crate::naming::split_name;
use crate::scan::{path_key, FolderIndex, FolderInfo, RootRole};
use crate::text::{name_term_weight, stem, stems, Keyword};
use crate::zone::{brand_of, source_keys_for_host};

const W_SOURCE: f32 = 6.0;
const W_DEEP: f32 = 4.0;
const W_LEARNED_STEMS: f32 = 3.0;
const W_LEXICAL: f32 = 3.0;
const W_CONTENT_LABELS: f32 = 3.0;
const W_LEARNED_CONTENT: f32 = 2.5;
const W_KIND: f32 = 0.9;
const W_LEARNED_EXT: f32 = 0.8;
const W_FREQUENCY: f32 = 0.5;
const W_RECENCY: f32 = 0.4;
const W_ACTIVITY: f32 = 0.2;
const W_CONCEPT: f32 = 1.6;
const W_DATE: f32 = 0.6;
/// Un « frère » du fichier dans le dossier (même début de nom).
const W_SIBLING: f32 = 1.5;
/// Apport du titre du document à la ressemblance de nom : quand le nom ne dit rien
/// (`m09mm1cb`, `WhatsApp Image…`), puis quand il parle déjà (mesuré sur l'historique réel :
/// au-delà, le titre d'un sujet de concours tire vers le dossier du concours plutôt que
/// vers celui du devoir où il a servi).
const TITLE_GAIN_BARE: f32 = 0.6;
const TITLE_GAIN_INFORMATIVE: f32 = 0.3;

/// Grandes familles de documents : des mots du fichier (nom ou contenu) qui annoncent un
/// genre de dossier, et les mots que portent ces dossiers. C'est ce qui permet, sans aucun
/// historique, d'envoyer un devis vers « Administratif » ou une partition vers « Musique ».
struct Concept {
    triggers: &'static [&'static str],
    folders: &'static [&'static str],
    /// Poids de la famille : faible pour les études, où presque tout le monde a déjà
    /// beaucoup de dossiers de cours (le contenu et les noms y départagent mieux).
    weight: f32,
}

const CONCEPTS: &[Concept] = &[
    // Papiers
    Concept {
        triggers: &[
            "facture", "devis", "contrat", "attestation", "certificat", "assurance", "impot", "imposition", "banque",
            "bancaire", "rib", "quittance", "bail", "loyer", "cvec", "caf", "mutuelle", "ameli", "urssaf", "justificatif",
            "formulaire", "cerfa", "inscription", "scolarite", "identite", "passeport", "naissance", "invoice", "receipt",
            "contract", "insurance", "tax", "bank", "statement", "certificate", "garantie", "abonnement", "resiliation",
            "echeancier", "amende", "procuration", "domiciliation",
        ],
        folders: &[
            "administratif", "administrative", "admin", "administration", "papier", "papiers", "paperasse", "factures",
            "banque", "assurances", "impots", "logement", "contrats", "justificatifs", "paperwork",
        ],
        weight: 1.0,
    },
    // Cours et études
    Concept {
        triggers: &[
            "cours", "chapitre", "td", "tp", "exercice", "corrige", "correction", "examen", "partiel", "colle", "ds", "dm",
            "devoir", "lecon", "polycopie", "poly", "amphi", "seminaire", "enonce", "sujet", "revision", "course",
            "lecture", "homework", "assignment", "exam", "syllabus", "tutorial", "concours", "annale", "annales",
        ],
        folders: &[
            "cours", "etude", "etudes", "ecole", "prepa", "fac", "universite", "hec", "polytechnique", "master", "licence",
            "semestre", "revision", "revisions", "examens", "colles", "concours", "annales", "school", "courses", "study",
        ],
        weight: 0.45,
    },
    // Voyages
    Concept {
        triggers: &[
            "billet", "booking", "reservation", "itinerary", "itineraire", "boarding", "embarquement", "vol", "flight", "train",
            "hotel", "airbnb", "sncf", "ouigo", "trip", "travel", "visa", "voucher", "ferry",
        ],
        folders: &["voyage", "voyages", "vacances", "trip", "trips", "travel", "sejour", "sejours"],
        weight: 1.0,
    },
    // Musique
    Concept {
        triggers: &[
            "partition", "trumpet", "trompette", "piano", "guitare", "guitar", "violon", "violin", "saxophone", "flute",
            "batterie", "drums", "chanson", "song", "chords", "lyrics", "paroles", "solfege",
        ],
        folders: &["musique", "music", "partitions", "chansons", "songs", "solfege"],
        weight: 1.0,
    },
    // CV et candidatures
    Concept {
        triggers: &["cv", "resume", "curriculum", "motivation", "candidature", "entretien", "interview", "recrutement", "internship", "alternance"],
        folders: &["cv", "candidatures", "emploi", "job", "jobs", "travail", "stage", "stages", "carriere", "career", "recrutement", "alternance"],
        weight: 0.9,
    },
    // Santé
    Concept {
        triggers: &["ordonnance", "medecin", "medical", "vaccination", "vaccin", "radiologie", "hopital", "pharmacie", "prescription"],
        folders: &["sante", "medical", "health", "medecin"],
        weight: 1.0,
    },
];

/// Correspondance par grande famille (0 à 1) : force de l'annonce dans le fichier, fois
/// la présence d'un mot de la famille dans le nom du dossier (pleine) ou d'un parent (partielle).
fn concept_match(sig: &FileSignals, f: &FolderInfo) -> f32 {
    let mut best = 0.0f32;
    for c in CONCEPTS {
        let trig: Vec<String> = c.triggers.iter().map(|w| stem(w)).collect();
        let mut strength = 0.0f32;
        if sig.name_and_title().any(|s| trig.contains(s)) {
            strength = 1.0;
        } else {
            // Dans le texte, un mot de la famille compte moins que dans le nom : un article
            // peut citer un « cours » sans en être un.
            for k in sig.content.iter().take(10) {
                if trig.contains(&k.stem) && k.weight >= 0.5 {
                    strength = strength.max(0.5 * k.weight.min(1.0));
                }
            }
        }
        if strength <= 0.0 {
            continue;
        }
        let words: Vec<String> = c.folders.iter().map(|w| stem(&crate::text::fold(w))).collect();
        let place = if f.name_stems.iter().any(|s| words.contains(s)) {
            1.0
        } else if f.ancestor_stems.iter().any(|s| words.contains(s)) {
            0.6
        } else {
            0.0
        };
        best = best.max(strength * place * c.weight);
    }
    best
}

/// Années (ou plages d'années) portées par le chemin d'un dossier sous sa racine :
/// « Prépa 2022-2025 » → 2022 à 2025, « Coupe de france Robotique 2027 » → 2027.
fn folder_years(index: &FolderIndex, f: &FolderInfo) -> Vec<(u32, u32)> {
    let root = &index.roots[f.root].path;
    let rel = f.path.strip_prefix(root).unwrap_or(&f.path);
    let mut out = Vec::new();
    for comp in rel.components() {
        let name = comp.as_os_str().to_string_lossy();
        let years: Vec<u32> = name
            .split(|c: char| !c.is_ascii_digit())
            .filter(|t| t.len() == 4)
            .filter_map(|t| t.parse::<u32>().ok())
            .filter(|y| (1990..=2099).contains(y))
            .collect();
        match years.as_slice() {
            [] => {}
            [y] => out.push((*y, *y)),
            ys => out.push((*ys.iter().min().unwrap(), *ys.iter().max().unwrap())),
        }
    }
    out
}

/// Années du document : dans son nom (sauf un nom d'appareil, dont la date est celle de la
/// prise de vue, pas du sujet), sinon parmi les mots-clés de son contenu.
fn document_years(sig: &FileSignals) -> Vec<u32> {
    let device = sig.stems.iter().any(|s| crate::text::name_term_weight(s) < 0.3 && !crate::text::is_year(s));
    let mut ys: Vec<u32> = if device { Vec::new() } else { sig.stems.iter().filter(|s| crate::text::is_year(s)).filter_map(|s| s.parse().ok()).collect() };
    if ys.is_empty() {
        ys = sig.title_stems.iter().filter(|s| crate::text::is_year(s)).filter_map(|s| s.parse().ok()).collect();
    }
    if ys.is_empty() {
        ys = sig.text_years.clone();
    }
    ys
}

/// Accord des dates (−0,5 à 1) : l'année du document tombe dans celle du dossier, la
/// frôle (un compte rendu de 2026 pour la coupe 2027), ou s'en éloigne nettement.
fn date_match(doc: &[u32], folder: &[(u32, u32)]) -> f32 {
    if doc.is_empty() || folder.is_empty() {
        return 0.0;
    }
    // Un document plus ancien que la période du dossier est souvent une référence
    // (annales, sujets d'autres années) : pas de pénalité. Plus récent, il appartient
    // probablement à une autre période.
    let accord = |y: u32, (a, b): (u32, u32)| -> f32 {
        if (a..=b).contains(&y) {
            1.0
        } else if y + 1 == a || y == b + 1 {
            0.3
        } else if y > b {
            -0.5
        } else {
            0.0
        }
    };
    doc.iter().flat_map(|&y| folder.iter().map(move |&r| accord(y, r))).fold(f32::MIN, f32::max)
}

pub use crate::zone::is_carrier;

/// Poids d'une source selon sa précision (et presque rien pour une messagerie).
fn source_level_weight(key: &str) -> f32 {
    let level = if key.starts_with("page:") {
        1.0
    } else if key.starts_with("host:") {
        0.85
    } else {
        0.6
    };
    if is_carrier(key) {
        // Une messagerie mène partout : un indice à peine au-dessus du bruit.
        level * 0.12
    } else {
        level
    }
}

/// Mots-clés du contenu pris en compte (les plus fréquents).
const CONTENT_TERMS: usize = 15;
/// En dessous de ce niveau d'indices, un dossier n'est pas proposé (sauf comme repli).
const MIN_EVIDENCE: f32 = 0.35;
/// Au-dessus, le moteur est sûr de sa première proposition.
pub const CONFIDENT_EVIDENCE: f32 = 1.2;
/// En dessous, on propose aussi de créer un nouveau dossier.
const NEW_FOLDER_BELOW: f32 = 0.9;

/// Ce que l'on sait du fichier à ranger.
#[derive(Debug, Clone)]
pub struct FileSignals {
    /// Racines des mots du nom du fichier.
    pub stems: Vec<String>,
    pub ext: String,
    pub kind: FileKind,
    /// Clés de source (`page:…`, `host:…`, `domain:…`).
    pub sources: Vec<String>,
    /// Site d'origine, pour l'affichage et la marque (`factures.edf.fr`).
    pub host: Option<String>,
    /// Mots-clés du contenu du fichier (vide si illisible ou pas encore lu).
    pub content: Vec<Keyword>,
    /// Racines des mots de sujet du titre du document, absents du nom (« Gyropode Segway »
    /// pour `TD_MSA_01_GYR.pdf`), s'il est connu. Les mots de genre (« corrigé »,
    /// « exercices ») en sont exclus : ils rapprocheraient de trop de dossiers.
    pub title_stems: Vec<String>,
    /// Tous les mots du titre, genre compris (pour les grandes familles : « Attestation… »).
    pub title_all: Vec<String>,
    /// Années les plus citées dans le texte du document.
    pub text_years: Vec<u32>,
    /// Nom réduit à ses lettres et chiffres (`m09mm1cb`), pour repérer ses « frères »
    /// dans les dossiers (`m09mm1e.pdf`, l'énoncé du même sujet).
    pub bare_stem: String,
}

/// Nom réduit à ses lettres et chiffres, sans marque de copie : `TD_MSA_01_GYR (1)` → `tdmsa01gyr`.
fn bare_name(file_name: &str) -> String {
    let (stem, _) = split_name(file_name);
    let mut st = stem.trim().to_string();
    // « (1) », « - Copie » : marques de doublon
    while st.ends_with(')') {
        match st.rfind('(') {
            Some(i) if st[i + 1..st.len() - 1].chars().all(|c| c.is_ascii_digit()) => st = st[..i].trim_end().to_string(),
            _ => break,
        }
    }
    crate::text::fold(&st).chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Ressemblance du nom avec le plus proche « frère » du dossier (0 à 1) : un long début
/// commun (`m09mm1cb` et `m09mm1e`, `DM16` et `DM16_corr`, `TD_MSA_01_GYR` et
/// `TD_MSA_01_GYR_C`). Les numéros qui suivent un même préfixe (`IMG_1234`, `IMG_1240`)
/// ne comptent que si presque tout le nom est commun.
fn closest_sibling<'a>(bare: &str, f: &'a FolderInfo) -> Option<(f32, &'a String)> {
    if bare.chars().count() < 4 {
        return None;
    }
    let mut best: Option<(f32, &String)> = None;
    for name in &f.recent_names {
        let other = bare_name(name);
        if other == bare || other.chars().count() < 4 {
            continue;
        }
        let lcp = bare.chars().zip(other.chars()).take_while(|(a, b)| a == b).count();
        let shorter = bare.chars().count().min(other.chars().count());
        if lcp < 4 {
            continue;
        }
        let ratio = lcp as f32 / shorter as f32;
        let strength = ((ratio - 0.6) / 0.4).clamp(0.0, 1.0);
        if strength > best.map(|b| b.0).unwrap_or(0.0) {
            best = Some((strength, name));
        }
    }
    best
}

impl FileSignals {
    pub fn new(file_name: &str, host: Option<&str>) -> FileSignals {
        let (stem_part, ext) = split_name(file_name);
        FileSignals {
            stems: stems(&stem_part),
            kind: FileKind::from_ext(&ext),
            ext: ext.to_lowercase(),
            sources: host.map(source_keys_for_host).unwrap_or_default(),
            host: host.map(|h| h.to_string()),
            content: Vec::new(),
            title_stems: Vec::new(),
            title_all: Vec::new(),
            text_years: Vec::new(),
            bare_stem: bare_name(file_name),
        }
    }

    /// Titre du document : ses mots rejoignent ceux du nom pour la comparaison avec les dossiers.
    pub fn with_title(mut self, title: Option<&str>) -> FileSignals {
        self.title_all = title.map(stems).unwrap_or_default();
        self.title_stems = self.title_all.iter().filter(|s| !self.stems.contains(s) && !crate::naming::is_doc_type_stem(s)).cloned().collect();
        self
    }

    /// Années tirées du texte (voir [`crate::text::years_in_text`]).
    pub fn with_text_years(mut self, years: Vec<u32>) -> FileSignals {
        self.text_years = years;
        self
    }

    /// Mots du nom puis du titre (genre compris).
    fn name_and_title(&self) -> impl Iterator<Item = &String> {
        self.stems.iter().chain(self.title_all.iter())
    }

    pub fn with_sources(mut self, sources: Vec<String>) -> FileSignals {
        if !sources.is_empty() {
            self.sources = sources;
        }
        self
    }

    pub fn with_content(mut self, content: Vec<Keyword>) -> FileSignals {
        self.content = content;
        self
    }
}

/// Un rangement passé, tel que le moteur l'apprend.
#[derive(Debug, Clone)]
pub struct LearnEvent {
    pub folder: PathBuf,
    pub sources: Vec<String>,
    pub ext: String,
    pub stems: Vec<String>,
    /// Racines des principaux mots du contenu.
    pub content: Vec<String>,
    pub ts_secs: u64,
}

#[derive(Debug, Clone, Default)]
struct Usage {
    count: u32,
    last_secs: u64,
}

type Counter = HashMap<String, f32>;

/// Ce que le moteur a appris des choix de l'utilisateur.
#[derive(Debug, Clone, Default)]
pub struct Learned {
    by_source: HashMap<String, Counter>,
    by_ext: HashMap<String, Counter>,
    by_stem: HashMap<String, Counter>,
    by_content: HashMap<String, Counter>,
    usage: HashMap<String, Usage>,
    paths: HashMap<String, PathBuf>,
}

impl Learned {
    pub fn from_events<'a>(events: impl IntoIterator<Item = &'a LearnEvent>) -> Learned {
        let mut l = Learned::default();
        for e in events {
            l.add(e);
        }
        l
    }

    pub fn add(&mut self, e: &LearnEvent) {
        let key = path_key(&e.folder);
        self.paths.insert(key.clone(), e.folder.clone());
        let bump = |map: &mut HashMap<String, Counter>, k: &str| {
            *map.entry(k.to_string()).or_default().entry(key.clone()).or_insert(0.0) += 1.0;
        };
        for s in &e.sources {
            bump(&mut self.by_source, s);
        }
        if !e.ext.is_empty() {
            bump(&mut self.by_ext, &e.ext.to_lowercase());
        }
        for s in &e.stems {
            bump(&mut self.by_stem, s);
        }
        for s in &e.content {
            bump(&mut self.by_content, s);
        }
        let u = self.usage.entry(key).or_default();
        u.count += 1;
        u.last_secs = u.last_secs.max(e.ts_secs);
    }

    pub fn is_empty(&self) -> bool {
        self.usage.is_empty()
    }

    /// Probabilité apprise « ce dossier sachant cet indice », atténuée quand on a peu
    /// d'exemples (1 exemple → ×0,67 ; 3 → ×0,86).
    fn prob(counter: Option<&Counter>, folder_key: &str) -> f32 {
        let Some(c) = counter else { return 0.0 };
        let total: f32 = c.values().sum();
        if total <= 0.0 {
            return 0.0;
        }
        let n = c.get(folder_key).copied().unwrap_or(0.0);
        (n / total) * (total / (total + 0.5))
    }

    /// Nombre de fichiers de cette source rangés dans ce dossier.
    pub fn source_count(&self, source: &str, folder: &Path) -> u32 {
        self.by_source.get(source).and_then(|c| c.get(&path_key(folder))).copied().unwrap_or(0.0) as u32
    }
}

/// Signature de contenu de chaque dossier : mots-clés des documents qu'il contient.
#[derive(Debug, Clone, Default)]
pub struct ContentIndex {
    folders: HashMap<String, Vec<(String, f32)>>,
    df: HashMap<String, u32>,
}

impl ContentIndex {
    /// Remplace la signature d'un dossier (mots-clés pondérés de ses documents).
    pub fn set_folder(&mut self, folder: &Path, keywords: Vec<(String, f32)>) {
        let key = path_key(folder);
        if let Some(old) = self.folders.remove(&key) {
            for (s, _) in old {
                if let Some(d) = self.df.get_mut(&s) {
                    *d = d.saturating_sub(1);
                }
            }
        }
        if keywords.is_empty() {
            return;
        }
        for (s, _) in &keywords {
            *self.df.entry(s.clone()).or_insert(0) += 1;
        }
        self.folders.insert(key, keywords);
    }

    /// Mélange les mots-clés d'un nouveau document dans la signature d'un dossier
    /// (`share` : part du nouveau document, par exemple 0,25).
    pub fn blend(&mut self, folder: &Path, keywords: &[(String, f32)], share: f32) {
        if keywords.is_empty() {
            return;
        }
        let key = path_key(folder);
        let mut merged: HashMap<String, f32> = HashMap::new();
        let old_share = if self.folders.contains_key(&key) { 1.0 - share } else { 0.0 };
        if let Some(old) = self.folders.get(&key) {
            for (s, w) in old {
                *merged.entry(s.clone()).or_insert(0.0) += w * old_share;
            }
        }
        let new_share = if old_share == 0.0 { 1.0 } else { share };
        for (s, w) in keywords {
            *merged.entry(s.clone()).or_insert(0.0) += w * new_share;
        }
        self.set_folder(folder, top_terms(merged, SIGNATURE_TERMS));
    }

    pub fn len(&self) -> usize {
        self.folders.len()
    }

    pub fn is_empty(&self) -> bool {
        self.folders.is_empty()
    }

    fn idf(&self, s: &str) -> f32 {
        let n = self.folders.len().max(1) as f32;
        let d = self.df.get(s).copied().unwrap_or(0) as f32;
        ((n + 1.0) / (d + 0.5)).ln().max(0.05)
    }

    /// Similarité cosinus (pondérée IDF) entre le contenu d'un fichier et un dossier,
    /// avec les mots partagés les plus parlants.
    fn similarity(&self, folder_key: &str, content: &[Keyword]) -> (f32, Vec<String>) {
        let Some(sig) = self.folders.get(folder_key) else { return (0.0, Vec::new()) };
        if content.is_empty() {
            return (0.0, Vec::new());
        }
        let folder: HashMap<&str, f32> = sig.iter().map(|(s, w)| (s.as_str(), w * self.idf(s))).collect();
        let mut dot = 0.0;
        let mut nu = 0.0;
        let mut shared: Vec<(f32, String)> = Vec::new();
        for k in content.iter().take(CONTENT_TERMS * 2) {
            let u = k.weight * self.idf(&k.stem);
            nu += u * u;
            if let Some(v) = folder.get(k.stem.as_str()) {
                dot += u * v;
                shared.push((u * v, k.word.clone()));
            }
        }
        let nv: f32 = folder.values().map(|v| v * v).sum();
        if dot <= 0.0 || nu <= 0.0 || nv <= 0.0 {
            return (0.0, Vec::new());
        }
        shared.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        (dot / (nu.sqrt() * nv.sqrt()), shared.into_iter().take(3).map(|(_, w)| w).collect())
    }
}

/// Nombre de mots gardés dans la signature de contenu d'un dossier.
pub const SIGNATURE_TERMS: usize = 40;

/// Garde les `n` termes les plus lourds, normalisés à 1 pour le premier.
pub fn top_terms(weights: HashMap<String, f32>, n: usize) -> Vec<(String, f32)> {
    let mut v: Vec<(String, f32)> = weights.into_iter().filter(|(_, w)| *w > 0.0).collect();
    v.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.0.cmp(&b.0)));
    v.truncate(n);
    if let Some(max) = v.first().map(|x| x.1) {
        for x in &mut v {
            x.1 /= max;
        }
    }
    v
}

/// Signature d'un dossier à partir des mots-clés de plusieurs de ses documents.
pub fn folder_signature(docs: &[Vec<(String, f32)>]) -> Vec<(String, f32)> {
    let mut sum: HashMap<String, f32> = HashMap::new();
    for d in docs {
        for (s, w) in d {
            *sum.entry(s.clone()).or_insert(0.0) += w;
        }
    }
    top_terms(sum, SIGNATURE_TERMS)
}

/// Pourquoi un dossier est proposé (affiché dans l'interface).
#[derive(Debug, Clone, PartialEq)]
pub enum Reason {
    /// Des fichiers de la même source y ont déjà été rangés.
    SameSource { host: String, count: u32, same_page: bool },
    /// Un fichier au nom proche s'y trouve déjà.
    SimilarFile(String),
    /// Mots en commun avec le nom du dossier ou de ses parents (racines).
    SimilarName(Vec<String>),
    /// Mots du contenu présents dans le nom du dossier ou de ses fichiers.
    ContentMatch(Vec<String>),
    /// Contenu proche des documents du dossier.
    SimilarContent(Vec<String>),
    /// Des fichiers semblables y ont déjà été rangés.
    PastChoices,
    /// Dossier adapté à ce type de fichier.
    SameType,
    /// Dossier souvent utilisé.
    Frequent,
    /// Proposition par défaut (aucun indice fort).
    Default,
}

impl Reason {
    pub fn id(&self) -> &'static str {
        match self {
            Reason::SameSource { .. } => "same_source",
            Reason::SimilarFile(_) => "similar_file",
            Reason::SimilarName(_) => "similar_name",
            Reason::ContentMatch(_) => "content_match",
            Reason::SimilarContent(_) => "similar_content",
            Reason::PastChoices => "past_choices",
            Reason::SameType => "same_type",
            Reason::Frequent => "frequent",
            Reason::Default => "default",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Suggestion {
    pub path: PathBuf,
    /// Score total (tri).
    pub score: f32,
    /// Part du score venant de vrais indices (hors activité et usage) : sert au seuil de confiance.
    pub evidence: f32,
    /// Raisons, de la plus parlante à la moins parlante.
    pub reasons: Vec<Reason>,
    /// Détail du score, indice par indice (diagnostic).
    pub parts: Vec<(&'static str, f32)>,
}

/// Proposition de dossier à créer quand rien d'existant ne convient.
#[derive(Debug, Clone, PartialEq)]
pub struct NewFolder {
    pub parent: PathBuf,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct Suggestions {
    pub folders: Vec<Suggestion>,
    pub new_folder: Option<NewFolder>,
    pub confident: bool,
}

/// Affinité entre un type de fichier et un dossier (« Photos » pour une image) :
/// pleine si le nom du dossier ne parle que de ce type, partielle s'il parle aussi
/// d'autre chose (« Programmes de colle » n'est pas un dossier d'installeurs).
fn kind_affinity(kind: FileKind, f: &FolderInfo) -> f32 {
    let words = kind.affinity_words();
    if words.is_empty() {
        return 0.0;
    }
    let is_kind_word = |s: &String| words.iter().any(|w| stem(w) == *s);
    let in_name = f.name_stems.iter().filter(|s| is_kind_word(s)).count();
    if in_name > 0 {
        let others = f.name_stems.iter().filter(|s| !is_kind_word(s) && !s.chars().all(|c| c.is_ascii_digit())).count();
        return match others {
            0 => 1.0,
            1 => 0.6,
            _ => 0.35,
        };
    }
    if f.ancestor_stems.iter().any(is_kind_word) {
        0.5
    } else {
        0.0
    }
}

/// Part des fichiers du dossier qui ont la même extension, fiable à partir de quelques fichiers.
fn ext_share(ext: &str, f: &FolderInfo) -> f32 {
    let total: u32 = f.ext_counts.values().sum();
    if total == 0 || ext.is_empty() {
        return 0.0;
    }
    let n = f.ext_counts.get(ext).copied().unwrap_or(0) as f32;
    (n / total as f32) * (total as f32 / 4.0).min(1.0)
}

fn prefix_match(a: &str, b: &str) -> bool {
    a.len() >= 4 && b.len() >= 4 && (a.starts_with(b) || b.starts_with(a))
}

/// Correspondance d'un mot avec le nom du dossier ou de ses parents (0 à 1).
fn label_strength(s: &str, f: &FolderInfo) -> f32 {
    if f.name_stems.iter().any(|n| n == s) {
        1.0
    } else if f.name_stems.iter().any(|n| prefix_match(n, s)) {
        0.75
    } else if f.ancestor_stems.iter().any(|n| n == s) {
        0.55
    } else if f.ancestor_stems.iter().any(|n| prefix_match(n, s)) {
        0.4
    } else {
        0.0
    }
}

/// Correspondance d'un mot avec les noms des fichiers du dossier (0 à 0,7).
fn files_strength(s: &str, f: &FolderInfo) -> f32 {
    let sampled = f.content.values().copied().max().unwrap_or(0).max(1).max(f.file_count.min(80));
    match f.content.get(s) {
        Some(&c) => 0.25 + 0.45 * ((c as f32 / sampled as f32) * 2.0).min(1.0),
        None => 0.0,
    }
}

/// Ressemblance lexicale entre des mots (pondérés) et un dossier.
/// Renvoie (score global, part due au nom du dossier, part due à ses fichiers, mots trouvés).
fn lexical(index: &FolderIndex, terms: &[(String, f32)], f: &FolderInfo) -> (f32, f32, f32, Vec<String>) {
    let (mut num, mut den, mut label_num, mut files_num) = (0.0, 0.0, 0.0, 0.0);
    let mut matched = Vec::new();
    for (s, w) in terms {
        let weight = w * index.idf_of(s);
        let l = label_strength(s, f);
        let fl = files_strength(s, f);
        num += weight * l.max(fl);
        label_num += weight * l;
        files_num += weight * fl;
        den += weight;
        if l.max(fl) >= 0.4 {
            matched.push(s.clone());
        }
    }
    if den <= 0.0 {
        return (0.0, 0.0, 0.0, matched);
    }
    (num / den, label_num / den, files_num / den, matched)
}

/// Fichier du dossier dont le nom ressemble le plus à celui du fichier à ranger.
fn similar_file(index: &FolderIndex, sig: &FileSignals, f: &FolderInfo) -> Option<String> {
    let mut best: Option<(f32, &String)> = None;
    for name in &f.recent_names {
        let (st, _) = split_name(name);
        let shared: f32 = stems(&st).iter().filter(|s| sig.stems.contains(s)).map(|s| index.idf_of(s) * name_term_weight(s)).sum();
        if shared > best.map(|b| b.0).unwrap_or(0.0) {
            best = Some((shared, name));
        }
    }
    best.filter(|(w, _)| *w >= 1.0).map(|(_, n)| n.clone())
}

/// Part de l'information du nom portée par des mots de sujet (0 à 1) : faible pour
/// `WhatsApp Scan 2024-12-20`, pleine pour `Facture EDF octobre`.
fn name_informativeness(index: &FolderIndex, stems: &[String]) -> f32 {
    let (mut num, mut den) = (0.0, 0.0);
    for s in stems {
        let idf = index.idf_of(s);
        num += idf * name_term_weight(s);
        den += idf;
    }
    if den > 0.0 {
        num / den
    } else {
        1.0
    }
}

fn learned_terms(index: &FolderIndex, map: &HashMap<String, Counter>, terms: &[(String, f32)], key: &str) -> f32 {
    let (mut num, mut den) = (0.0, 0.0);
    for (s, w) in terms {
        let weight = w * index.idf_of(s);
        num += weight * Learned::prob(map.get(s), key);
        den += weight;
    }
    if den > 0.0 {
        num / den
    } else {
        0.0
    }
}

/// Meilleure correspondance de source (page > site > domaine) et le nombre de fichiers concernés.
fn source_score(learned: &Learned, sig: &FileSignals, key: &str) -> (f32, u32, bool) {
    let mut best = (0.0f32, 0u32, false);
    for s in &sig.sources {
        let p = Learned::prob(learned.by_source.get(s), key) * source_level_weight(s);
        if p > best.0 {
            let count = learned.by_source.get(s).and_then(|c| c.get(key)).copied().unwrap_or(0.0) as u32;
            best = (p, count, s.starts_with("page:"));
        }
    }
    best
}

/// Note un dossier. `info` est absent pour un dossier connu uniquement par l'historique
/// (hors des racines indexées, choisi via « Parcourir »).
fn score_folder(
    index: &FolderIndex,
    learned: &Learned,
    content_index: &ContentIndex,
    sig: &FileSignals,
    path: &Path,
    info: Option<&FolderInfo>,
    now_secs: u64,
) -> Suggestion {
    let key = path_key(path);
    let name_terms: Vec<(String, f32)> = sig.stems.iter().map(|s| (s.clone(), 1.0)).collect();
    // Le titre du document s'ajoute au nom sans jamais le diluer : pleinement si le nom ne
    // dit rien (`m09mm1cb`, `WhatsApp Image…`, `TD MSA 01`), en appoint sinon.
    let title_terms: Vec<(String, f32)> = sig.title_stems.iter().map(|s| (s.clone(), 1.0)).collect();
    let bare_name = name_informativeness(index, &sig.stems) < 0.5 || sig.stems.iter().all(|s| s.chars().count() <= 3);
    let title_gain = if bare_name { TITLE_GAIN_BARE } else { TITLE_GAIN_INFORMATIVE };
    let content_terms: Vec<(String, f32)> = sig.content.iter().take(CONTENT_TERMS).map(|k| (k.stem.clone(), k.weight)).collect();
    let word_of = |s: &str| sig.content.iter().find(|k| k.stem == s).map(|k| k.word.clone()).unwrap_or_else(|| s.to_string());
    let mut reasons = Vec::new();

    // 1. Même source
    let (source, source_n, same_page) = source_score(learned, sig, &key);
    if source > 0.25 && source_n > 0 {
        reasons.push(Reason::SameSource {
            host: sig.host.clone().unwrap_or_default(),
            count: source_n,
            same_page,
        });
    }

    // 2. Nom du fichier ↔ dossier (atténué si le nom ne dit que l'appareil et la date)
    let name_info = name_informativeness(index, &sig.stems);
    let (lex, lex_label, lex_files, matched) = match info {
        Some(f) => {
            let (l, ll, lf, mut m) = lexical(index, &name_terms, f);
            let (l, ll, lf) = (l * name_info, ll * name_info, lf * name_info);
            if title_terms.is_empty() {
                (l, ll, lf, m)
            } else {
                let (tl, tll, tlf, tm) = lexical(index, &title_terms, f);
                m.extend(tm);
                let add = |a: f32, b: f32| a + title_gain * b * (1.0 - a);
                (add(l, tl), add(ll, tll), add(lf, tlf), m)
            }
        }
        None => (0.0, 0.0, 0.0, Vec::new()),
    };
    if lex > 0.15 && !matched.is_empty() {
        let example = info.and_then(|f| similar_file(index, sig, f));
        match example {
            Some(name) if lex_files >= 0.35 && lex_files >= lex_label * 0.6 => reasons.push(Reason::SimilarFile(name)),
            _ => reasons.push(Reason::SimilarName(matched)),
        }
    }

    // 3. Contenu ↔ nom du dossier et de ses fichiers
    let (content_labels, content_matched) = match info {
        Some(f) if !content_terms.is_empty() => {
            let (c, _, _, m) = lexical(index, &content_terms, f);
            // Un mot isolé en commun ne suffit pas : seuil, puis racine pour valoriser les vrais recoupements.
            ((c - 0.04).max(0.0).sqrt().min(1.0), m)
        }
        _ => (0.0, Vec::new()),
    };
    if content_labels > 0.3 && !content_matched.is_empty() {
        reasons.push(Reason::ContentMatch(content_matched.iter().take(3).map(|s| word_of(s)).collect()));
    }

    // 4. Contenu ↔ contenu des documents du dossier
    let (cos, shared) = content_index.similarity(&key, &sig.content);
    // En dessous de 0,08, la ressemblance de contenu relève du hasard.
    let mut deep = ((cos - 0.08) * 2.2).clamp(0.0, 1.0);
    // Une racine ou un dossier fourre-tout (« Documents ») mêle tous les sujets : sa
    // ressemblance de contenu compte moitié.
    if info.map(|f| f.depth == 0 || crate::scan::is_container_name(&f.name_stems)).unwrap_or(false) {
        deep *= 0.5;
    }
    if deep > 0.25 && !shared.is_empty() {
        reasons.push(Reason::SimilarContent(shared));
    }

    // 5. Apprentissage
    let lstems = learned_terms(index, &learned.by_stem, &name_terms, &key) * name_info;
    let lcontent = learned_terms(index, &learned.by_content, &content_terms, &key);
    // L'extension apprise ne départage rien pour les documents (tout est en PDF).
    let generic_ext = matches!(sig.kind, FileKind::Document | FileKind::Spreadsheet | FileKind::Presentation | FileKind::Other);
    let lext = if generic_ext { 0.0 } else { Learned::prob(learned.by_ext.get(&sig.ext), &key) };
    if lstems > 0.15 || lcontent > 0.2 {
        reasons.push(Reason::PastChoices);
    }

    // 4 bis. Un « frère » du fichier dans le dossier (énoncé et corrigé d'un même sujet).
    let closest = info.and_then(|f| closest_sibling(&sig.bare_stem, f));
    let sibling = closest.map(|c| c.0).unwrap_or(0.0) * name_info.max(0.3);
    if sibling >= 0.5 && !reasons.iter().any(|r| matches!(r, Reason::SimilarFile(_))) {
        if let Some((_, name)) = closest {
            reasons.push(Reason::SimilarFile(name.clone()));
        }
    }

    // 5 bis. Grande famille (devis → Administratif) et dates (2026 ↔ « … 2025-2027 »).
    let concept = info.map(|f| concept_match(sig, f)).unwrap_or(0.0);
    let date = info.map(|f| date_match(&document_years(sig), &folder_years(index, f))).unwrap_or(0.0);

    // 6. Type de fichier. Pour les documents (PDF, Word…), presque tous les dossiers en
    // contiennent : l'extension ne départage rien, seuls des noms explicites comptent.
    let generic_kind = matches!(sig.kind, FileKind::Document | FileKind::Spreadsheet | FileKind::Presentation | FileKind::Other);
    let media_root = info.map(|f| f.depth == 0 && media_role_matches(index.roots[f.root].role, sig.kind)).unwrap_or(false);
    let kind = info
        .map(|f| {
            let share = if generic_kind { 0.0 } else { ext_share(&sig.ext, f) * 0.8 };
            // La racine Musique pour un MP3, Images pour une photo : leur place naturelle.
            let role = if media_root { 0.85 } else { 0.0 };
            kind_affinity(sig.kind, f).max(share).max(role)
        })
        .unwrap_or(0.0);
    if kind >= 0.5 {
        reasons.push(Reason::SameType);
    }

    // La date départage des dossiers déjà indiqués ; seule, elle ne désigne rien (un
    // README qui cite 2025 n'a rien à faire dans « Prépa 2022-2025 »).
    let other = W_SOURCE * source + W_DEEP * deep + W_LEARNED_STEMS * lstems + W_LEXICAL * lex + W_SIBLING * sibling + W_CONTENT_LABELS * content_labels + W_LEARNED_CONTENT * lcontent + W_CONCEPT * concept;
    let date = if date > 0.0 { date * (other / 1.5).clamp(0.0, 1.0) } else { date };
    let parts = vec![
        ("source", W_SOURCE * source),
        ("contenu_dossier", W_DEEP * deep),
        ("nom_appris", W_LEARNED_STEMS * lstems),
        ("nom", W_LEXICAL * lex),
        ("voisin", W_SIBLING * sibling),
        ("contenu_nom", W_CONTENT_LABELS * content_labels),
        ("contenu_appris", W_LEARNED_CONTENT * lcontent),
        ("type", W_KIND * kind),
        ("ext_apprise", W_LEARNED_EXT * lext),
        ("famille", W_CONCEPT * concept),
        ("date", W_DATE * date),
    ];
    let mut evidence: f32 = parts.iter().map(|(_, v)| v).sum();
    // Dossier fabriqué par un programme (espace de travail daté, `Page_files`…) : jamais
    // proposé, sauf si l'utilisateur y a déjà rangé quelque chose lui-même.
    let mut machine = 0.0;
    if info.map(|f| f.is_generated).unwrap_or(false) && !learned.usage.contains_key(&key) {
        machine = evidence;
        evidence = 0.0;
    }

    // L'habitude (dossiers fréquents, récents) ne fait que départager des dossiers
    // déjà pertinents : sans indice réel, elle ne doit pas faire remonter un dossier.
    let mut habit = 0.0;
    if let Some(u) = learned.usage.get(&key) {
        let max_count = learned.usage.values().map(|u| u.count).max().unwrap_or(1).max(1) as f32;
        let freq = (1.0 + u.count as f32).ln() / (1.0 + max_count).ln();
        let age_days = now_secs.saturating_sub(u.last_secs) as f32 / 86_400.0;
        habit += W_FREQUENCY * freq + W_RECENCY * (-age_days / 21.0).exp();
    }
    let mut penalty = 0.0;
    if let Some(f) = info {
        let age_days = now_secs.saturating_sub(f.modified_secs) as f32 / 86_400.0;
        habit += W_ACTIVITY * (-age_days / 60.0).exp();
        // Racine, ou dossier au nom de racine (« Documents » dans OneDrive) : trop vague,
        // sauf la racine Musique, Images ou Vidéos pour un fichier de ce type.
        if (f.depth == 0 || crate::scan::is_container_name(&f.name_stems)) && !media_root {
            penalty += 0.3;
        }
        if f.is_code_project {
            penalty += 0.6;
        }
    }
    // Au plus la moitié de l'habitude, et seulement pour un dossier déjà bien indiqué :
    // elle départage des dossiers proches, elle ne renverse pas un écart d'indices.
    let habit = habit * (evidence / 2.0).clamp(0.0, 0.5);
    let score = evidence + habit - penalty;
    let mut parts = parts;
    if machine > 0.0 {
        parts.push(("dossier_fabrique", -machine));
    }
    parts.push(("habitude", habit));
    parts.push(("penalite", -penalty));
    Suggestion { path: path.to_path_buf(), score, evidence, reasons, parts }
}

/// Nom de dossier évident d'après les mots du fichier (`facture` → `Factures`).
const KEYWORD_FOLDERS: &[(&str, &str)] = &[
    ("facture", "Factures"),
    ("invoice", "Factures"),
    ("devis", "Devis"),
    ("quote", "Devis"),
    ("contrat", "Contrats"),
    ("contract", "Contrats"),
    ("releve", "Relevés"),
    ("statement", "Relevés"),
    ("quittance", "Quittances"),
    ("loyer", "Logement"),
    ("bail", "Logement"),
    ("recu", "Reçus"),
    ("receipt", "Reçus"),
    ("bulletin", "Bulletins de salaire"),
    ("payslip", "Bulletins de salaire"),
    ("impot", "Impôts"),
    ("imposition", "Impôts"),
    ("assurance", "Assurances"),
    ("insurance", "Assurances"),
    ("banque", "Banque"),
    ("mutuelle", "Santé"),
    ("ordonnance", "Santé"),
    ("cour", "Cours"),
    ("td", "Cours"),
    ("tp", "Cours"),
    ("amphi", "Cours"),
    ("chapitre", "Cours"),
    ("exercice", "Cours"),
    ("partiel", "Cours"),
    ("examen", "Cours"),
    ("lecture", "Cours"),
    ("cv", "CV et candidatures"),
    ("resume", "CV et candidatures"),
    ("candidature", "CV et candidatures"),
    ("motivation", "CV et candidatures"),
    ("billet", "Voyages"),
    ("boarding", "Voyages"),
    ("reservation", "Voyages"),
    ("booking", "Voyages"),
    ("itinerary", "Voyages"),
    ("memoire", "Mémoire"),
    ("these", "Mémoire"),
    ("rapport", "Rapports"),
    ("report", "Rapports"),
    ("notice", "Notices"),
    ("manual", "Notices"),
    ("manuel", "Notices"),
    ("recette", "Recettes"),
    ("wallpaper", "Fonds d'écran"),
    ("partition", "Partitions"),
    ("trumpet", "Partitions"),
    ("trompette", "Partitions"),
    ("piano", "Partitions"),
    ("guitare", "Partitions"),
    ("guitar", "Partitions"),
    ("violon", "Partitions"),
    ("saxophone", "Partitions"),
];

/// Nom proposé pour un nouveau dossier : d'après le nom du fichier, puis son contenu,
/// puis le site, puis le type de fichier.
fn new_folder_name(sig: &FileSignals) -> String {
    let content_stems: Vec<String> = sig.content.iter().take(5).map(|k| k.stem.clone()).collect();
    for s in sig.name_and_title().chain(content_stems.iter()) {
        if let Some((_, name)) = KEYWORD_FOLDERS.iter().find(|(k, _)| stem(k) == *s) {
            return name.to_string();
        }
    }
    if matches!(sig.kind, FileKind::Document | FileKind::Spreadsheet | FileKind::Presentation) {
        // Le sujet principal du document (« Biométhane »), s'il est net.
        if let Some(k) = sig.content.first().filter(|k| k.word.chars().count() >= 4) {
            let second = sig.content.get(1).map(|k| k.weight).unwrap_or(0.0);
            if second < 0.95 || sig.content.len() < 3 {
                return crate::text::capitalize_first(&k.word);
            }
        }
        if let Some(brand) = sig.host.as_deref().and_then(brand_of).filter(|_| !sig.sources.iter().all(|s| is_carrier(s))) {
            return brand;
        }
    }
    sig.kind.default_folder_name().to_string()
}

/// La racine Musique, Images ou Vidéos correspond-elle au type du fichier ?
fn media_role_matches(role: RootRole, kind: FileKind) -> bool {
    matches!((role, kind), (RootRole::Music, FileKind::Audio) | (RootRole::Pictures, FileKind::Image) | (RootRole::Videos, FileKind::Video))
}

/// Racine adaptée au type de fichier (Images pour une photo…), sinon Documents, sinon la première.
fn default_root(index: &FolderIndex, kind: FileKind) -> Option<PathBuf> {
    let role = match kind {
        FileKind::Image => RootRole::Pictures,
        FileKind::Video => RootRole::Videos,
        FileKind::Audio => RootRole::Music,
        _ => RootRole::Documents,
    };
    index
        .root_with_role(role)
        .or_else(|| index.root_with_role(RootRole::Documents))
        .or_else(|| index.roots.first())
        .map(|r| r.path.clone())
}

/// Indices et note du moteur pour des dossiers précis (les sous-dossiers que
/// l'utilisateur ouvre dans la fenêtre), dans l'ordre donné : `(indices, note)`.
pub fn rate_folders(
    index: &FolderIndex,
    learned: &Learned,
    content_index: &ContentIndex,
    sig: &FileSignals,
    paths: &[PathBuf],
    now_secs: u64,
) -> Vec<(f32, f32)> {
    paths
        .iter()
        .map(|p| {
            let info = index.find(p).map(|i| &index.folders[i]);
            let s = score_folder(index, learned, content_index, sig, p, info, now_secs);
            (s.evidence, s.score)
        })
        .collect()
}

/// Propose jusqu'à `k` dossiers, du plus au moins probable, et éventuellement un dossier à créer.
pub fn suggest(
    index: &FolderIndex,
    learned: &Learned,
    content_index: &ContentIndex,
    sig: &FileSignals,
    now_secs: u64,
    k: usize,
) -> Suggestions {
    let mut all: Vec<Suggestion> = index
        .folders
        .iter()
        .map(|f| score_folder(index, learned, content_index, sig, &f.path, Some(f), now_secs))
        .collect();
    // Dossiers connus seulement par l'historique (choisis via « Parcourir », hors racines).
    for path in learned.paths.values() {
        if index.find(path).is_none() && path.is_dir() {
            all.push(score_folder(index, learned, content_index, sig, path, None, now_secs));
        }
    }
    all.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));

    // Deux copies d'un même dossier (Bureau local et Bureau dans OneDrive) : une seule
    // proposition, la plus active, pour ne pas gaspiller une place.
    // On compare le chemin sous la racine, en tenant « OneDrive › Bureau › X » pour
    // « Bureau › X » ; deux dossiers de même nom ailleurs (« Bureau › Travail › Colle » et
    // « Bureau › Administratif › Travail › Colle ») restent bien distincts.
    let canon = |n: &str| -> String {
        let f = crate::text::fold(n);
        match f.as_str() {
            "desktop" => "bureau".to_string(),
            "pictures" => "images".to_string(),
            "music" => "musique".to_string(),
            "videos" => "videos".to_string(),
            _ => f,
        }
    };
    let twin_key = |p: &Path| -> String {
        let Some(i) = index.find(p) else { return crate::scan::path_key(p) };
        let root = &index.roots[index.folders[i].root];
        let rel: Vec<String> = p.strip_prefix(&root.path).map(|r| r.components().map(|c| canon(&c.as_os_str().to_string_lossy())).collect()).unwrap_or_default();
        // Racine nommée par son rôle (Bureau, Images…), sauf pour un nuage où le premier
        // niveau (« Bureau », « Documents ») joue ce rôle.
        let (head, rest): (String, &[String]) = match root.role {
            crate::scan::RootRole::Cloud if !rel.is_empty() => (rel[0].clone(), &rel[1..]),
            crate::scan::RootRole::Cloud => ("cloud".into(), &rel[..]),
            _ => (canon(&root.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()), &rel[..]),
        };
        format!("{head}/{}", rest.join("/"))
    };
    let activity = |p: &Path| index.find(p).map(|i| index.folders[i].modified_secs).unwrap_or(0);
    // Copie plus ancienne d'un dossier déplacé ailleurs (« OneDrive › Bureau › Physique »
    // et « Bureau › Prépa › Physique ») : même nom, mêmes fichiers pour l'essentiel.
    let near_twin = |a: &Path, b: &Path| -> bool {
        let (Some(ia), Some(ib)) = (index.find(a), index.find(b)) else { return false };
        let (fa, fb) = (&index.folders[ia], &index.folders[ib]);
        let name = |p: &Path| p.file_name().map(|n| canon(&n.to_string_lossy())).unwrap_or_default();
        if name(a) != name(b) || fa.recent_names.len() < 2 || fb.recent_names.len() < 2 {
            return false;
        }
        let shared = fa.recent_names.iter().filter(|n| fb.recent_names.contains(n)).count();
        shared * 10 >= fa.recent_names.len().min(fb.recent_names.len()) * 6
    };
    let used = |p: &Path| learned.usage.contains_key(&path_key(p));
    let mut folders: Vec<Suggestion> = Vec::new();
    for cand in all.iter().filter(|s| s.evidence >= MIN_EVIDENCE) {
        let tk = twin_key(&cand.path);
        match folders.iter().position(|f| twin_key(&f.path) == tk || near_twin(&f.path, &cand.path)) {
            Some(i) => {
                // Deux copies : celle que l'utilisateur a déjà choisie, sinon la plus active.
                // À égalité, la copie locale plutôt que celle du nuage (souvent une sauvegarde
                // de l'ancien Bureau).
                let in_cloud = |p: &Path| index.find(p).map(|j| index.roots[index.folders[j].root].role == crate::scan::RootRole::Cloud).unwrap_or(false);
                let (an, ao) = (activity(&cand.path), activity(&folders[i].path));
                let keep_new = match (used(&cand.path), used(&folders[i].path)) {
                    (true, false) => true,
                    (false, true) => false,
                    _ if an > ao + 86_400 => true,
                    _ if ao > an + 86_400 => false,
                    _ => in_cloud(&folders[i].path) && !in_cloud(&cand.path),
                };
                if keep_new {
                    let score = folders[i].score.max(cand.score);
                    folders[i] = Suggestion { score, ..cand.clone() };
                }
            }
            None if folders.len() < k => folders.push(cand.clone()),
            None => {}
        }
    }
    // Une racine (« Bureau », « Documents ») n'est qu'un repli : elle ne dispense pas de
    // proposer un nouveau dossier quand rien de précis ne colle.
    let is_root = |p: &Path| index.find(p).map(|i| index.folders[i].depth == 0).unwrap_or(false);
    // Une simple famille (« c'est un papier administratif ») oriente, mais ne dit pas
    // qu'il existe déjà un dossier pour ce sujet : on propose aussi d'en créer un.
    let specific = |s: &Suggestion| s.evidence - s.parts.iter().filter(|(k, _)| *k == "famille").map(|(_, v)| *v).sum::<f32>();
    let best_evidence = folders.iter().find(|s| !is_root(&s.path)).map(specific).unwrap_or(0.0);

    // Repli : la racine adaptée au type de fichier.
    if folders.len() < k {
        if let Some(root) = default_root(index, sig.kind) {
            if !folders.iter().any(|s| path_key(&s.path) == path_key(&root)) {
                folders.push(Suggestion { path: root, score: 0.0, evidence: 0.0, reasons: vec![Reason::Default], parts: Vec::new() });
            }
        }
    }

    let new_folder = if best_evidence < NEW_FOLDER_BELOW {
        let name = new_folder_name(sig);
        let name_stems = stems(&name);
        let parent = default_root(index, sig.kind);
        // Si un dossier de ce nom existe déjà, c'est lui qu'il faut proposer, pas un doublon.
        let existing = index.folders.iter().find(|f| !name_stems.is_empty() && f.name_stems == name_stems);
        match (existing, parent) {
            (Some(f), _) => {
                if !folders.iter().any(|s| path_key(&s.path) == path_key(&f.path)) {
                    let s = Suggestion { path: f.path.clone(), score: 0.0, evidence: 0.0, reasons: vec![Reason::SameType], parts: Vec::new() };
                    if folders.len() >= k {
                        folders.pop();
                    }
                    folders.push(s);
                }
                None
            }
            (None, Some(parent)) => Some(NewFolder { parent, name }),
            (None, None) => None,
        }
    } else {
        None
    };

    Suggestions { confident: best_evidence >= CONFIDENT_EVIDENCE, folders, new_folder }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::{scan, Root, ScanOptions};
    use crate::testutil::TempDir;
    use crate::text::keywords;

    const NOW: u64 = 1_790_000_000;

    fn fixture() -> (TempDir, FolderIndex) {
        let t = TempDir::new("engine");
        for f in [
            "Documents/HEC/Cours/Microéconomie/TD1 micro.pdf",
            "Documents/HEC/Cours/Microéconomie/TD2 micro.pdf",
            "Documents/HEC/Cours/Finance d'entreprise/Chapitre 1.pdf",
            "Documents/HEC/Parcours Engagement/Rapport de mission.docx",
            "Documents/Factures/EDF/Facture EDF septembre.pdf",
            "Documents/Factures/Orange/Facture Orange.pdf",
            "Documents/Administratif/Assurance habitation.pdf",
            "Documents/PSC/Note de synthèse.pdf",
            "Documents/DM ANGLAIS.docx",
            "Documents/TIPE PHYSIQUE DES VAGUES.docx",
            "Pictures/Vacances Italie/IMG_001.jpg",
            "Pictures/Captures d'écran/Capture 1.png",
        ] {
            t.file(f, b"x");
        }
        let roots = vec![
            Root { path: t.path().join("Documents"), role: RootRole::Documents },
            Root { path: t.path().join("Pictures"), role: RootRole::Pictures },
        ];
        let idx = scan(&roots, &ScanOptions::default());
        (t, idx)
    }

    fn names(s: &Suggestions, root: &Path) -> Vec<String> {
        s.folders
            .iter()
            .map(|f| f.path.strip_prefix(root).unwrap_or(&f.path).to_string_lossy().replace('\\', "/"))
            .collect()
    }

    fn go(idx: &FolderIndex, learned: &Learned, sig: &FileSignals) -> Suggestions {
        suggest(idx, learned, &ContentIndex::default(), sig, NOW, 3)
    }

    fn event(folder: PathBuf, sources: &[&str], name: &str, content: &str) -> LearnEvent {
        let (st, ext) = split_name(name);
        LearnEvent {
            folder,
            sources: sources.iter().map(|s| s.to_string()).collect(),
            ext,
            stems: stems(&st),
            content: keywords(content, 15).into_iter().map(|k| k.stem).collect(),
            ts_secs: NOW - 3600,
        }
    }

    #[test]
    fn lexical_match_wins_cold_start() {
        let (t, idx) = fixture();
        let s = go(&idx, &Learned::default(), &FileSignals::new("TD3_micro.pdf", None));
        assert_eq!(names(&s, t.path())[0], "Documents/HEC/Cours/Microéconomie");
        // Les deux fichiers ont la même date dans le test : l'un ou l'autre sert d'exemple.
        assert!(matches!(&s.folders[0].reasons[0], Reason::SimilarFile(n) if n.starts_with("TD") && n.ends_with("micro.pdf")));

        let s = go(&idx, &Learned::default(), &FileSignals::new("facture-edf-octobre.pdf", None));
        assert_eq!(names(&s, t.path())[0], "Documents/Factures/EDF");
        assert!(s.confident);
    }

    #[test]
    fn same_page_wins_after_a_single_filing() {
        let (t, idx) = fixture();
        let micro = t.path().join("Documents/HEC/Cours/Microéconomie");
        let page = ["page:moodle.hec.fr/course/view.php?id=42", "host:moodle.hec.fr", "domain:hec.fr"];
        let learned = Learned::from_events([&event(micro, &page, "td-elasticite.pdf", "")]);
        // « Chapitre 2 » ressemble à la Finance par son nom, mais vient de la page du cours de micro.
        let sig = FileSignals::new("Chapitre 2.pdf", Some("moodle.hec.fr")).with_sources(page.iter().map(|s| s.to_string()).collect());
        let s = go(&idx, &learned, &sig);
        assert_eq!(names(&s, t.path())[0], "Documents/HEC/Cours/Microéconomie");
        assert_eq!(s.folders[0].reasons[0], Reason::SameSource { host: "moodle.hec.fr".into(), count: 1, same_page: true });
    }

    #[test]
    fn same_site_wins_over_generic_name() {
        let (t, idx) = fixture();
        let edf = t.path().join("Documents/Factures/EDF");
        let learned = Learned::from_events([&event(edf, &["host:particulier.edf.fr", "domain:edf.fr"], "doc.pdf", "")]);
        let s = go(&idx, &learned, &FileSignals::new("document.pdf", Some("particulier.edf.fr")));
        assert_eq!(names(&s, t.path())[0], "Documents/Factures/EDF");
        assert!(matches!(s.folders[0].reasons[0], Reason::SameSource { count: 1, same_page: false, .. }));
    }

    #[test]
    fn habit_never_wins_without_evidence() {
        let (t, idx) = fixture();
        // Trois dossiers utilisés souvent et récemment…
        let mut events = Vec::new();
        for (i, f) in ["Documents/Administratif", "Documents/PSC", "Documents/Factures/Orange"].iter().enumerate() {
            for _ in 0..(5 + i) {
                events.push(event(t.path().join(f), &[], "x.pdf", ""));
            }
        }
        let learned = Learned::from_events(&events);
        // …mais un document sur la microéconomie, au nom illisible.
        let sig = FileSignals::new("fejbchdshj.pdf", None)
            .with_content(keywords("Microéconomie. Élasticité-prix de la demande. La microéconomie étudie la demande.", 30));
        let s = go(&idx, &learned, &sig);
        assert_eq!(names(&s, t.path())[0], "Documents/HEC/Cours/Microéconomie");
        // Un document sans rapport avec aucun dossier : l'habitude ne crée pas de fausse certitude.
        let sig = FileSignals::new("fejbchdshj.pdf", None)
            .with_content(keywords("Biométhane ISDND déchets enfouissement biogaz injection émission filière", 30));
        let s = go(&idx, &learned, &sig);
        assert!(!s.confident);
        assert!(s.folders.iter().all(|f| f.evidence < CONFIDENT_EVIDENCE));
    }

    #[test]
    fn mail_attachments_follow_their_content_not_the_mailbox() {
        let (t, idx) = fixture();
        let admin = t.path().join("Documents/Administratif");
        let mail = ["host:mail.yahoo.com", "domain:yahoo.com"];
        let learned = Learned::from_events([&event(admin, &mail, "attestation.pdf", "")]);
        let text = "Microéconomie. Élasticité-prix de la demande. La microéconomie étudie la demande.";
        let sig = FileSignals::new("TD.pdf", Some("mail.yahoo.com"))
            .with_sources(mail.iter().map(|s| s.to_string()).collect())
            .with_content(keywords(text, 30));
        let s = go(&idx, &learned, &sig);
        assert_eq!(names(&s, t.path())[0], "Documents/HEC/Cours/Microéconomie");
        assert!(is_carrier("page:mail.google.com/mail/u/0"));
        assert!(!is_carrier("host:moodle.hec.fr"));
    }

    #[test]
    fn reads_content_when_the_name_says_nothing() {
        let (t, idx) = fixture();
        let text = "Microéconomie. Élasticité-prix de la demande. La microéconomie étudie la demande, \
                    l'offre et l'équilibre. Microéconomie appliquée.";
        let sig = FileSignals::new("document (3).pdf", None).with_content(keywords(text, 30));
        let s = go(&idx, &Learned::default(), &sig);
        assert_eq!(names(&s, t.path())[0], "Documents/HEC/Cours/Microéconomie");
        assert!(matches!(&s.folders[0].reasons[0], Reason::ContentMatch(w) if w[0] == "microéconomie"));
    }

    #[test]
    fn content_of_folders_guides_new_documents() {
        let (t, idx) = fixture();
        let mut ci = ContentIndex::default();
        let psc = keywords("drones armée guerre intelligence artificielle défense drones guerre stratégie", 25);
        ci.set_folder(&t.path().join("Documents/PSC"), psc.iter().map(|k| (k.stem.clone(), k.weight)).collect());
        let micro = keywords("élasticité demande offre équilibre marché surplus", 25);
        ci.set_folder(&t.path().join("Documents/HEC/Cours/Microéconomie"), micro.iter().map(|k| (k.stem.clone(), k.weight)).collect());
        let compta = keywords("facture montant consommation électricité kwh", 25);
        ci.set_folder(&t.path().join("Documents/Factures/EDF"), compta.iter().map(|k| (k.stem.clone(), k.weight)).collect());

        let sig = FileSignals::new("article.pdf", None)
            .with_content(keywords("Les drones transforment la guerre. Défense et intelligence artificielle : les drones.", 30));
        let s = suggest(&idx, &Learned::default(), &ci, &sig, NOW, 3);
        assert_eq!(names(&s, t.path())[0], "Documents/PSC");
        assert!(matches!(&s.folders[0].reasons[0], Reason::SimilarContent(w) if w.contains(&"drones".to_string())));
    }

    #[test]
    fn device_names_do_not_beat_content() {
        // Un scan WhatsApp d'un sujet de maths : le dossier plein de photos WhatsApp ne
        // doit pas passer devant le dossier de maths dont le contenu ressemble.
        let t = TempDir::new("device");
        for f in [
            "Images/Stage Lyon/WhatsApp Image 2026-10-05 at 17.58.12.jpeg",
            "Images/Stage Lyon/WhatsApp Image 2026-10-05 at 18.02.40.jpeg",
            "Documents/Maths/DS/DS09/Sujet DS09.pdf",
        ] {
            t.file(f, b"x");
        }
        let roots = vec![
            Root { path: t.path().join("Documents"), role: RootRole::Documents },
            Root { path: t.path().join("Images"), role: RootRole::Pictures },
        ];
        let idx = scan(&roots, &ScanOptions::default());
        let mut ci = ContentIndex::default();
        let maths = keywords("suite série intégrale fonction dérivée groupe ordre éléments anneau cardinal", 25);
        ci.set_folder(&t.path().join("Documents/Maths/DS/DS09"), maths.iter().map(|k| (k.stem.clone(), k.weight)).collect());
        let sig = FileSignals::new("WhatsApp Scan 2024-12-20 at 17.17.10 (1).pdf", Some("mail.yahoo.com"))
            .with_content(keywords("Soit G un groupe fini. Démontrer que l'ordre de tout élément divise le cardinal du groupe. Anneaux et entiers.", 30));
        let s = suggest(&idx, &Learned::default(), &ci, &sig, NOW, 3);
        assert_eq!(names(&s, t.path())[0], "Documents/Maths/DS/DS09");
    }

    #[test]
    fn machine_made_folders_stay_behind() {
        // Espaces de travail d'outils (dossiers datés) et fichiers de pages web enregistrées.
        let t = TempDir::new("machine");
        for f in [
            "Documents/Codex/2026-10-10/r-s/work/general.txt",
            "Documents/Codex/2026-10-05/c-e/work/page7.png",
            "Documents/Anglais/Work and society.docx",
            "Bureau/Projet/01-Remediation - JupyterLab_files/remediation.js",
        ] {
            t.file(f, b"x");
        }
        let roots = vec![
            Root { path: t.path().join("Documents"), role: RootRole::Documents },
            Root { path: t.path().join("Bureau"), role: RootRole::Desktop },
        ];
        let idx = scan(&roots, &ScanOptions::default());
        assert!(idx.folders.iter().any(|f| f.is_generated && f.path.ends_with("work")));
        let s = go(&idx, &Learned::default(), &FileSignals::new("10-Work_23.docx", None));
        assert_eq!(names(&s, t.path())[0], "Documents/Anglais");
        let s = go(&idx, &Learned::default(), &FileSignals::new("01-Remediation.ipynb", None));
        assert!(!names(&s, t.path())[0].contains("_files"), "{:?}", names(&s, t.path()));
        // Une fois choisi par l'utilisateur, un tel dossier redevient une proposition normale.
        let work = t.path().join("Documents/Codex/2026-10-10/r-s/work");
        let learned = Learned::from_events([&event(work.clone(), &[], "notes work.txt", "")]);
        let s = go(&idx, &learned, &FileSignals::new("work plan.txt", None));
        assert_eq!(s.folders[0].path, work);
    }

    #[test]
    fn recent_habit_does_not_beat_better_evidence() {
        // Jean vient de ranger deux PDF dans un projet ; une attestation d'assurance arrive :
        // le dossier du projet (récent, fréquent) ne doit pas passer devant Administratif.
        let (t, idx) = fixture();
        let projet = t.path().join("Documents/HEC/Parcours Engagement");
        let learned = Learned::from_events([
            &event(projet.clone(), &[], "Eurobot_General_Rules.pdf", "robot match table points"),
            &event(projet.clone(), &[], "CR Réu de démarrage.pdf", "réunion robot équipe"),
            &event(projet.clone(), &[], "Planning Jean.pdf", "planning semaine robot"),
        ]);
        let sig = FileSignals::new("001-ATTESTATION JEAN 2025-2026.pdf", Some("mail.yahoo.com"))
            .with_content(keywords("Allianz Habitation. Attestation d'assurance habitation : le contrat couvre le logement.", 30));
        let s = go(&idx, &learned, &sig);
        assert_eq!(names(&s, t.path())[0], "Documents/Administratif", "{:?}", s.folders.iter().map(|f| (f.path.clone(), f.parts.clone())).collect::<Vec<_>>());
    }

    #[test]
    fn twin_folders_are_proposed_once() {
        let t = TempDir::new("twins");
        for f in ["Bureau/Administratif/Résultat scolaire/Bulletin.pdf", "OneDrive/Bureau/Administratif/Résultat scolaire/Bulletin.pdf"] {
            t.file(f, b"x");
        }
        let roots = vec![
            Root { path: t.path().join("Bureau"), role: RootRole::Desktop },
            Root { path: t.path().join("OneDrive"), role: RootRole::Cloud },
        ];
        let idx = scan(&roots, &ScanOptions::default());
        let s = go(&idx, &Learned::default(), &FileSignals::new("Résultat scolaire 2026.pdf", None));
        let n = names(&s, t.path());
        assert_eq!(n.iter().filter(|p| p.ends_with("Administratif/Résultat scolaire")).count(), 1, "{n:?}");
    }

    #[test]
    fn twins_across_desktop_and_onedrive_bureau() {
        let t = TempDir::new("twins2");
        for f in ["Desktop/Tableau/a.mp4", "OneDrive/Bureau/Tableau/b.mp4"] {
            t.file(f, b"x");
        }
        let roots = vec![
            Root { path: t.path().join("Desktop"), role: RootRole::Desktop },
            Root { path: t.path().join("OneDrive"), role: RootRole::Cloud },
        ];
        let idx = scan(&roots, &ScanOptions::default());
        let s = go(&idx, &Learned::default(), &FileSignals::new("tableau_8108762.mp4", None));
        let n = names(&s, t.path());
        assert_eq!(n.iter().filter(|p| p.ends_with("Tableau")).count(), 1, "{n:?}");
    }

    #[test]
    fn kind_affinity_needs_a_folder_about_that_kind() {
        let t = TempDir::new("kinds");
        for f in ["Documents/Programmes de colle/colle1.pdf", "Documents/Logiciels/old.msi"] {
            t.file(f, b"x");
        }
        let roots = vec![Root { path: t.path().join("Documents"), role: RootRole::Documents }];
        let idx = scan(&roots, &ScanOptions::default());
        let colle = idx.folders.iter().find(|f| f.path.ends_with("Programmes de colle")).unwrap();
        assert!(kind_affinity(FileKind::Installer, colle) < 0.5);
    }

    #[test]
    fn siblings_and_titles_place_cryptic_names() {
        let t = TempDir::new("siblings");
        for f in [
            "Documents/Maths/DS/DS07/m09mm1e.pdf",
            "Documents/Maths/DS/DS07/Notes DS07.pdf",
            "Documents/Maths/DS/DS02/m12mm2e.pdf",
            "Documents/SI/TD/Gyropode/notice gyropode segway.pdf",
            "Documents/SI/Cours/cours statique.pdf",
        ] {
            t.file(f, b"x");
        }
        let roots = vec![Root { path: t.path().join("Documents"), role: RootRole::Documents }];
        let idx = scan(&roots, &ScanOptions::default());
        let none = Learned::default();
        let ci = ContentIndex::default();
        // Le corrigé (`…cb`) rejoint l'énoncé (`…e`) du même sujet.
        let s = suggest(&idx, &none, &ci, &FileSignals::new("m09mm1cb.pdf", None), NOW, 3);
        assert!(s.folders[0].path.ends_with("DS07"), "{:?}", s.folders.iter().map(|f| &f.path).collect::<Vec<_>>());
        // Un nom-code muet suit le titre du document.
        let sig = FileSignals::new("TD_MSA_01_GYR.pdf", None).with_title(Some("Gyropode Segway"));
        let s = suggest(&idx, &none, &ci, &sig, NOW, 3);
        assert!(s.folders[0].path.ends_with("Gyropode"), "{:?}", s.folders.iter().map(|f| &f.path).collect::<Vec<_>>());
    }

    #[test]
    fn machine_dir_names() {
        use crate::scan::is_machine_dir_name;
        assert!(is_machine_dir_name("2026-10-10"));
        assert!(is_machine_dir_name("20261010"));
        assert!(is_machine_dir_name("2026-10-10 14.32.10"));
        assert!(is_machine_dir_name("Page_files"));
        assert!(is_machine_dir_name("021f0c7d-ccdf-4d3e-b8d0-3f5e9ffc466e"));
        assert!(!is_machine_dir_name("2026"));
        assert!(!is_machine_dir_name("Voyage 2026-10"));
        assert!(!is_machine_dir_name("Factures"));
        assert!(!is_machine_dir_name("DS09"));
    }

    #[test]
    fn signatures_and_blending() {
        let a = vec![("drone".to_string(), 1.0), ("guerre".to_string(), 0.5)];
        let b = vec![("drone".to_string(), 1.0), ("armee".to_string(), 1.0)];
        let sig = folder_signature(&[a.clone(), b]);
        assert_eq!(sig[0], ("drone".to_string(), 1.0));
        let mut ci = ContentIndex::default();
        let f = PathBuf::from("/x/PSC");
        ci.blend(&f, &a, 0.25);
        assert_eq!(ci.len(), 1);
        ci.blend(&f, &[(stem("satellite"), 1.0)], 0.25);
        let (cos, _) = ci.similarity(&path_key(&f), &keywords("satellite satellite drone", 10));
        assert!(cos > 0.0);
    }

    #[test]
    fn learns_from_content_of_past_choices() {
        let (t, idx) = fixture();
        let target = t.path().join("Documents/HEC/Parcours Engagement");
        let learned = Learned::from_events([&event(target, &[], "scan 12.pdf", "association bénévoles solidarité mission terrain association")]);
        let sig = FileSignals::new("scan 13.pdf", None).with_content(keywords("Bilan de la mission : les bénévoles de l'association", 30));
        let s = go(&idx, &learned, &sig);
        assert_eq!(names(&s, t.path())[0], "Documents/HEC/Parcours Engagement");
    }

    #[test]
    fn images_go_to_pictures() {
        let (t, idx) = fixture();
        let s = go(&idx, &Learned::default(), &FileSignals::new("Screenshot 2026-10-10 101010.png", None));
        let n = names(&s, t.path());
        assert!(n.iter().any(|p| p.starts_with("Pictures")), "{n:?}");
    }

    #[test]
    fn proposes_new_folder_when_nothing_fits() {
        let (t, idx) = fixture();
        let s = go(&idx, &Learned::default(), &FileSignals::new("Devis plombier salle de bain.pdf", None));
        assert!(!s.confident);
        // Un devis est un papier : Administratif d'abord, et un dossier « Devis » à créer.
        assert_eq!(names(&s, t.path())[0], "Documents/Administratif");
        let nf = s.new_folder.expect("nouveau dossier proposé");
        assert_eq!(nf.name, "Devis");
        assert_eq!(nf.parent, t.path().join("Documents"));
        assert!(!s.folders.is_empty(), "toujours au moins un dossier existant proposé");
    }

    #[test]
    fn new_folder_name_from_content() {
        let (_t, idx) = fixture();
        let sig = FileSignals::new("scan_0042.pdf", None).with_content(keywords("Contrat de location. Le présent contrat est conclu entre…", 30));
        let s = go(&idx, &Learned::default(), &sig);
        assert_eq!(s.new_folder.map(|n| n.name).as_deref(), Some("Contrats"));
    }

    #[test]
    fn no_duplicate_new_folder_if_it_exists() {
        let (_t, idx) = fixture();
        let s = go(&idx, &Learned::default(), &FileSignals::new("facture_free_mobile.pdf", None));
        assert!(s.new_folder.is_none());
        assert!(s.folders.iter().any(|f| f.path.ends_with("Factures")));
    }

    #[test]
    fn loose_files_in_root_still_help() {
        let (t, idx) = fixture();
        let s = go(&idx, &Learned::default(), &FileSignals::new("DM anglais 3.docx", None));
        assert_eq!(names(&s, t.path())[0], "Documents");
    }
}
