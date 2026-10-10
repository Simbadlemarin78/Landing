//! Règles automatiques (V1.1).
//!
//! Quand l'utilisateur range trois fois de suite des fichiers semblables au même
//! endroit (même site, ou même mot dans le nom pour une même extension), Landing lui
//! propose de le faire automatiquement. Une règle n'existe **que** s'il l'a acceptée,
//! et chaque rangement automatique se notifie avec « Annuler ».
//!
//! Ce module ne fait que décider : quelle règle proposer, quelle règle s'applique à
//! un fichier. La persistance et l'interface sont dans l'application.

use std::path::{Path, PathBuf};

use crate::engine::is_carrier;
use crate::fsops::same_path;
use crate::naming::is_generic_word;
use crate::scan::path_key;

/// Nombre de rangements identiques avant de proposer une règle.
pub const RULE_AFTER: usize = 3;
/// Rangements récents examinés pour vérifier que l'habitude est stable.
const CONSISTENCY_WINDOW: usize = 6;

/// Ce qui déclenche une règle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trigger {
    /// Fichiers venant de cette page ou de ce site (`page:…`, `host:…`).
    Source(String),
    /// Fichiers dont le nom contient ce mot (racine), avec cette extension.
    NameWord { stem: String, ext: String },
}

impl Trigger {
    /// Identifiant stable, pour la persistance et les refus mémorisés.
    pub fn key(&self) -> String {
        match self {
            Trigger::Source(k) => format!("src:{k}"),
            Trigger::NameWord { stem, ext } => format!("word:{stem}.{ext}"),
        }
    }

    pub fn from_key(key: &str) -> Option<Trigger> {
        if let Some(src) = key.strip_prefix("src:") {
            return (src.starts_with("page:") || src.starts_with("host:")).then(|| Trigger::Source(src.to_string()));
        }
        let rest = key.strip_prefix("word:")?;
        let (stem, ext) = rest.rsplit_once('.')?;
        (!stem.is_empty() && !ext.is_empty()).then(|| Trigger::NameWord { stem: stem.to_string(), ext: ext.to_string() })
    }

    /// Le fichier décrit remplit-il la condition ?
    pub fn matches(&self, file: &Observation) -> bool {
        match self {
            Trigger::Source(k) => file.sources.iter().any(|s| s == k),
            Trigger::NameWord { stem, ext } => file.ext.eq_ignore_ascii_case(ext) && file.name_stems.iter().any(|s| s == stem),
        }
    }

    fn priority(&self) -> u8 {
        match self {
            Trigger::Source(k) if k.starts_with("page:") => 0,
            Trigger::Source(_) => 1,
            Trigger::NameWord { .. } => 2,
        }
    }
}

/// Un fichier (rangé ou qui vient d'arriver), vu par les règles.
#[derive(Debug, Clone, Default)]
pub struct Observation {
    /// Dossier où il a été rangé (vide pour un fichier qui vient d'arriver).
    pub folder: PathBuf,
    /// Clés de source (`page:…`, `host:…`, `domain:…`).
    pub sources: Vec<String>,
    /// Racines des mots du nom d'origine.
    pub name_stems: Vec<String>,
    /// Extension en minuscules.
    pub ext: String,
}

/// Une règle acceptée par l'utilisateur.
#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub id: String,
    pub trigger: Trigger,
    pub folder: PathBuf,
    pub enabled: bool,
}

/// Règle à proposer après un rangement.
#[derive(Debug, Clone, PartialEq)]
pub struct Proposal {
    pub trigger: Trigger,
    pub folder: PathBuf,
    /// Nombre de fichiers concernés déjà rangés dans ce dossier.
    pub count: usize,
}

/// Mot du nom assez parlant pour fonder une règle.
fn distinctive_stem(s: &str) -> bool {
    s.chars().count() >= 4 && s.chars().any(|c| c.is_alphabetic()) && !is_generic_word(s) && !crate::naming::is_gibberish_word(s)
}

/// Déclencheurs possibles pour un fichier, du plus précis au plus large.
pub fn candidate_triggers(file: &Observation) -> Vec<Trigger> {
    let mut out: Vec<Trigger> = Vec::new();
    for s in &file.sources {
        if (s.starts_with("page:") || s.starts_with("host:")) && !is_carrier(s) {
            out.push(Trigger::Source(s.clone()));
        }
    }
    if !file.ext.is_empty() {
        for st in file.name_stems.iter().filter(|s| distinctive_stem(s)) {
            out.push(Trigger::NameWord { stem: st.clone(), ext: file.ext.to_lowercase() });
        }
    }
    out
}

/// Règle à proposer juste après le rangement de `latest` (déjà inclus en fin de
/// `history`, du plus ancien au plus récent) : les [`RULE_AFTER`] derniers fichiers
/// concernés sont allés au même endroit, et aucun ailleurs récemment.
///
/// `known` : clés déjà réglées (règles existantes ou propositions refusées).
pub fn propose(history: &[Observation], latest: &Observation, known: &[String]) -> Option<Proposal> {
    let mut best: Option<(Proposal, u8)> = None;
    for trigger in candidate_triggers(latest) {
        if known.contains(&trigger.key()) {
            continue;
        }
        let recent: Vec<&Observation> = history.iter().rev().filter(|o| trigger.matches(o)).take(CONSISTENCY_WINDOW).collect();
        if recent.len() < RULE_AFTER || !recent.iter().all(|o| same_path(&o.folder, &latest.folder)) {
            continue;
        }
        let candidate = Proposal { trigger: trigger.clone(), folder: latest.folder.clone(), count: recent.len() };
        let better = match &best {
            None => true,
            Some((b, p)) => trigger.priority() < *p || (trigger.priority() == *p && candidate.count > b.count),
        };
        if better {
            let p = trigger.priority();
            best = Some((candidate, p));
        }
    }
    best.map(|(p, _)| p)
}

/// Règle qui s'applique à ce fichier, s'il y en a une et une seule destination.
/// Si deux règles actives envoient le fichier à deux endroits différents, on ne
/// devine pas : le fichier passe par la fenêtre comme d'habitude.
pub fn matching<'a>(rules: &'a [Rule], file: &Observation) -> Option<&'a Rule> {
    let mut hits: Vec<&Rule> = rules.iter().filter(|r| r.enabled && r.trigger.matches(file)).collect();
    hits.sort_by_key(|r| r.trigger.priority());
    let first = *hits.first()?;
    let target = path_key(&first.folder);
    hits.iter().all(|r| path_key(&r.folder) == target).then_some(first)
}

/// Vrai si une règle de ce dossier ne mène plus nulle part.
pub fn folder_missing(rule: &Rule) -> bool {
    !Path::new(&rule.folder).is_dir()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::stems;

    fn obs(folder: &str, name: &str, ext: &str, sources: &[&str]) -> Observation {
        Observation {
            folder: PathBuf::from(folder),
            sources: sources.iter().map(|s| s.to_string()).collect(),
            name_stems: stems(name),
            ext: ext.into(),
        }
    }

    #[test]
    fn trigger_keys_round_trip() {
        for t in [
            Trigger::Source("host:particulier.edf.fr".into()),
            Trigger::Source("page:moodle.hec.fr/course/view.php?id=12".into()),
            Trigger::NameWord { stem: "eurobot".into(), ext: "pdf".into() },
        ] {
            assert_eq!(Trigger::from_key(&t.key()), Some(t));
        }
        assert_eq!(Trigger::from_key("src:domain:edf.fr"), None);
        assert_eq!(Trigger::from_key("word:.pdf"), None);
    }

    #[test]
    fn proposes_after_three_files_from_the_same_site() {
        let edf = ["host:particulier.edf.fr", "domain:edf.fr"];
        let mut h = vec![
            obs("C:/D/Factures/EDF", "facture_edf_aout", "pdf", &edf),
            obs("C:/D/Cours", "TD2 micro", "pdf", &["host:moodle.hec.fr"]),
            obs("C:/D/Factures/EDF", "facture_edf_septembre", "pdf", &edf),
        ];
        let two = h.last().unwrap().clone();
        assert_eq!(propose(&h, &two, &[]), None, "deux fichiers ne suffisent pas");
        h.push(obs("C:/D/Factures/EDF", "facture_edf_octobre", "pdf", &edf));
        let latest = h.last().unwrap().clone();
        let p = propose(&h, &latest, &[]).expect("règle proposée");
        assert_eq!(p.trigger, Trigger::Source("host:particulier.edf.fr".into()));
        assert_eq!(p.count, 3);
        // Déjà acceptée ou refusée : on ne repropose pas la même.
        let known = vec![p.trigger.key()];
        let again = propose(&h, &latest, &known).expect("repli sur le mot du nom");
        assert!(matches!(again.trigger, Trigger::NameWord { .. }));
    }

    #[test]
    fn no_proposal_when_habit_is_not_stable() {
        let s = ["host:www.sncf-connect.com"];
        let h = vec![
            obs("C:/D/Voyages/Lyon", "billet_lyon", "pdf", &s),
            obs("C:/D/Voyages/Rome", "billet_rome", "pdf", &s),
            obs("C:/D/Voyages/Lyon", "billet_lyon_retour", "pdf", &s),
            obs("C:/D/Voyages/Lyon", "billet_lyon_2", "pdf", &s),
        ];
        let latest = h.last().unwrap().clone();
        // Le site et le mot « billet » ont mené à deux dossiers : pas de règle.
        // Le mot « lyon » est cohérent (3 fois Lyon).
        let p = propose(&h, &latest, &[]).expect("le mot lyon est stable");
        assert_eq!(p.trigger, Trigger::NameWord { stem: "lyon".into(), ext: "pdf".into() });
    }

    #[test]
    fn mail_and_chat_sources_never_make_rules() {
        let y = ["host:mail.yahoo.com", "domain:yahoo.com"];
        let h = vec![
            obs("C:/D/A", "a1 zzz", "png", &y),
            obs("C:/D/A", "b2 zzz", "png", &y),
            obs("C:/D/A", "c3 zzz", "png", &y),
        ];
        assert_eq!(propose(&h, h.last().unwrap(), &[]), None);
    }

    #[test]
    fn generic_words_never_make_rules() {
        let h = vec![obs("C:/D/A", "scan 001", "pdf", &[]), obs("C:/D/A", "scan 002", "pdf", &[]), obs("C:/D/A", "scan 003", "pdf", &[])];
        assert_eq!(propose(&h, h.last().unwrap(), &[]), None);
    }

    #[test]
    fn matching_picks_the_rule_and_refuses_conflicts() {
        let edf = Rule { id: "r1".into(), trigger: Trigger::Source("host:particulier.edf.fr".into()), folder: "C:/D/Factures/EDF".into(), enabled: true };
        let facture = Rule { id: "r2".into(), trigger: Trigger::NameWord { stem: "factur".into(), ext: "pdf".into() }, folder: "C:/D/Factures".into(), enabled: true };
        let file = obs("", "facture_octobre", "pdf", &["host:particulier.edf.fr"]);
        assert_eq!(matching(&[edf.clone()], &file).map(|r| r.id.as_str()), Some("r1"));
        assert_eq!(matching(&[edf.clone(), facture.clone()], &file), None, "deux destinations : on demande");
        let paused = Rule { enabled: false, ..edf.clone() };
        assert_eq!(matching(&[paused, facture.clone()], &file).map(|r| r.id.as_str()), Some("r2"));
        let other = obs("", "facture_octobre", "docx", &[]);
        assert_eq!(matching(&[facture], &other), None, "extension différente");
    }
}
