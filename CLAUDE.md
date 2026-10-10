# Landing : notes pour les sessions de travail

App de bureau Windows (Tauri 2) qui propose, à chaque téléchargement terminé, où ranger le fichier et comment le nommer. Produit payant visé ; voir `docs/PRODUCT.md` (spécification validée) et `docs/ARCHITECTURE.md`.

## Règles du projet

- **Ne jamais écraser ni supprimer** un fichier utilisateur : toujours `landing_core::fsops::move_no_clobber`, et `trash::delete` (corbeille) uniquement sur clic explicite.
- La logique métier va dans `crates/landing-core` (aucune dépendance, tests obligatoires). `src-tauri` reste une couche mince ; les appels système sont dans `platform.rs` (Win32) et `ocr.rs` (WinRT, crate `windows` à la même version que Tauri).
- Jamais d'automatisme sans accord : une règle n'existe que si l'utilisateur l'a acceptée (`rules.rs`), chaque rangement automatique se notifie avec « Annuler », et annuler met la règle en pause.
- L'arborescence de l'utilisateur ne quitte jamais le PC. Le contenu des fichiers sensibles (`sensitive.rs`) non plus.
- Textes de l'interface en français et en anglais (`ui/js/i18n.js`, `src-tauri/src/tray.rs`). Ton : tutoiement, phrases courtes, verbes d'action.
- Interface : HTML/CSS/JS natifs, `// @ts-check`, sans framework. Un seul élément fort : le « panneau » jaune de destination (`--sign`).

## Commandes

```powershell
cargo test -p landing-core
npx tauri build --debug --no-bundle   # binaire de dev : target\debug\landing.exe
npx tauri build                       # installeur NSIS
```

Boucle de dev à distance : `DEV-RUNNER.cmd` exécute les actions déposées dans `.dev\requests\<id>.txt` (env, install, test, check, build, run, stop, bundle, clean-app-data). Journal de l'app en dev : `.dev\app.log`. Diagnostic d'un fichier (versions de dev) : déposer son chemin dans `.dev\explain\x.txt`, lire `x.out.txt`.

Historique git : `.git-backup\landing.bundle` (`git clone .git-backup\landing.bundle landing-git`).

## Où est quoi

- `crates/landing-core/src` : `engine` (dossiers), `rules` (règles automatiques), `naming` (noms), `extract`/`zip`/`inflate` (texte des documents), `sensitive`, `scan` (index), `zone` (site d'origine, messageries), `fsops` (déplacements sûrs).
- `src-tauri/src` : `state` (file, analyse, rangement, règles appliquées), `commands` (fenêtre de rangement), `manage` (fenêtre principale : chiffres, règles, réglages, grand ménage), `content` + `ocr` (lecture), `deep` (contenu des dossiers), `watcher`, `windows`, `tray`, `store`.
- `ui/` : `popup.html` (fenêtre de rangement), `history.html` (fenêtre principale à onglets), `js/mock.js` (aperçu navigateur : `?mock=…`).

## Versions constatées (Cargo.lock, octobre 2026)

tauri 2.12, tauri-plugin-dialog 2.8, tauri-plugin-autostart 2.7, tauri-plugin-single-instance 2.5, notify 8.2, dirs 6, trash 5.2.
