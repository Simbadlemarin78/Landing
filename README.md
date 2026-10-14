# Landing

Chaque téléchargement rangé et bien nommé en un clic, au moment où il arrive.

Quand un téléchargement se termine, une petite fenêtre apparaît en bas à droite de l'écran, sans prendre le clavier. Elle propose trois de tes dossiers (avec la raison de chaque proposition) et un nom propre. Entrée, et le fichier est rangé. Tout est annulable pendant 30 jours depuis « Où sont partis tes fichiers ».

- 100 % local pour le choix des dossiers : ton arborescence ne quitte jamais ton PC.
- Jamais d'écrasement, jamais de suppression sans clic.
- Windows 10 et 11. Français et anglais.

## Installer (testeurs)

Lancer `Landing_0.2.4_x64-setup.exe` (dans `target\release\bundle\nsis\` après `npx tauri build`). L'installeur n'est pas encore signé : Windows affiche « Windows a protégé votre ordinateur » ; cliquer sur « Informations complémentaires », puis « Exécuter quand même ». Landing s'installe pour l'utilisateur courant (sans droits d'administrateur), démarre avec Windows, et vit dans la zone de notification.

## Démarrer (développement)

Prérequis : Rust (MSVC), Node.js, Build Tools C++ de Visual Studio, WebView2 (inclus dans Windows 11).

```powershell
npm install
npx tauri dev
```

Voir [docs/PRODUCT.md](docs/PRODUCT.md) pour la spécification et [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) pour le fonctionnement interne.

## Contribuer

- **Tests du cœur** (logique métier, sans dépendance) : `cargo test -p landing-core`.
- **Interface sans Rust** : servir le dossier `ui/` (`python -m http.server 8765` depuis `ui/`) et ouvrir `popup.html?mock=batch` (ou `single`, `installer`, `dup`, `welcome`, `rule`, `auto`) et `history.html?mock=1`.
- **Règles du projet** : voir [CLAUDE.md](CLAUDE.md). En bref : jamais d'écrasement ni de suppression définitive, logique dans `crates/landing-core` avec tests, textes en français et en anglais.
- **Aucune donnée personnelle dans le dépôt** : pas de vrais noms de fichiers, d'historique, de chemins ou de documents d'un utilisateur dans les tests ou les exemples. Inventer des exemples.
- Une branche par changement, puis une pull request vers `main`.
