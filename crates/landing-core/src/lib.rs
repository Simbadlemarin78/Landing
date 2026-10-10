//! # landing-core
//!
//! Toute la logique métier de Landing, sans interface ni dépendance externe :
//!
//! - [`download`] : reconnaître un téléchargement terminé (et ignorer les fichiers temporaires des navigateurs) ;
//! - [`zone`] : lire le site d'origine d'un fichier (flux `Zone.Identifier` écrit par Windows) ;
//! - [`kind`] : catégorie d'un fichier selon son extension ;
//! - [`text`] : normalisation, découpage en mots, racines, mots-clés d'un contenu ;
//! - [`extract`] (+ [`zip`], [`inflate`]) : texte des documents Office, OpenDocument, HTML, RTF ;
//! - [`naming`] : nettoyage et propositions de noms sans IA ;
//! - [`sensitive`] : détection locale des fichiers sensibles (IBAN, n° de sécu, carte bancaire, mots-clés) ;
//! - [`scan`] : indexation des dossiers de l'utilisateur ;
//! - [`engine`] : moteur de suggestion de dossiers (historique, source, contenu, ressemblance) ;
//! - [`rules`] : règles automatiques proposées après 3 rangements identiques ;
//! - [`fsops`] : déplacement sans jamais écraser, repli inter-disques, comparaison de fichiers.
//!
//! Le crate applicatif (`src-tauri`) ne fait que brancher ces briques sur le système
//! (surveillance du dossier, fenêtres, icône, persistance).

pub mod download;
pub mod engine;
pub mod extract;
pub mod fsops;
pub mod inflate;
pub mod kind;
pub mod naming;
pub mod rules;
pub mod scan;
pub mod sensitive;
pub mod text;
pub mod zip;
pub mod zone;

#[cfg(test)]
pub(crate) mod testutil;
