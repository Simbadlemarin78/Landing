# Architecture

```
landing/
├── crates/landing-core/   Logique métier, sans dépendance, testée (cargo test -p landing-core)
├── src-tauri/             Application Windows (Tauri 2) : système, fenêtres, persistance
├── ui/                    Interface (HTML/CSS/JS natifs, sans étape de build)
├── scripts/dev-runner.ps1 Boucle de développement locale (actions fixes)
└── docs/                  Spécification produit et architecture
```

## Pourquoi cette découpe

- **`landing-core` n'a aucune dépendance.** Toute l'intelligence (moteur de dossiers, noms, détection des fichiers sensibles, déplacements sûrs) compile et se teste en quelques secondes, sur n'importe quelle machine, sans Windows ni interface. C'est la partie qui doit être juste ; elle porte 54 tests.
- **`src-tauri` reste mince.** Il branche le cœur sur le système : surveillance du dossier, fenêtres, icône, fichiers de données. Les appels Win32 sont isolés dans `platform.rs`, ce qui facilitera un portage Mac.
- **`ui/` sans framework ni bundler.** Trois écrans, chargés localement : du JavaScript moderne en modules suffit, démarre instantanément et se vérifie avec `// @ts-check`. Un faux cœur (`ui/js/mock.js`) permet de travailler l'interface dans un navigateur (`popup.html?mock=batch`).

## Le trajet d'un téléchargement

1. **`watcher.rs`** reçoit les notifications du système sur le dossier Téléchargements, plus un balayage toutes les 20 s par sécurité. Il ignore les fichiers temporaires des navigateurs (`.crdownload`, `.part`…) et attend que le fichier soit complet : renommage final du navigateur, ou taille stable si le fichier a été créé directement. Les fichiers déjà présents au démarrage ne sont jamais proposés spontanément.
2. **`state.rs › analyze`** lit le site d'origine (flux `Zone.Identifier` écrit par Windows), propose des noms (`naming`), vérifie la sensibilité (`sensitive`) et interroge le moteur (`engine`). La recherche de doublon (comparaison octet par octet des fichiers de même taille) est faite ensuite, en arrière-plan, pour ne pas retarder la fenêtre.
3. **`enqueue`** ajoute le fichier à la file, met à jour l'icône et émet `queue-changed`.
4. **`ui/js/popup.js`** relit la file, dessine, mesure la hauteur et demande `popup_show`. La fenêtre, préchargée et cachée depuis le démarrage, s'affiche via `SetWindowPos(… SWP_NOACTIVATE)` : elle apparaît au premier plan **sans prendre le clavier**.
5. **`commit_item`** déplace avec `move_no_clobber` (jamais d'écrasement, repli copie vérifiée entre disques), enregistre l'historique, nourrit l'apprentissage et met à jour l'index.

## Le moteur de dossiers (`engine.rs`)

Score d'un dossier = somme d'indices indépendants :

| Indice | Poids |
|---|---|
| Même source : fichiers de cette page / ce site / ce domaine déjà rangés ici (`page:` > `host:` > `domain:`) | 6,0 |
| Contenu des dossiers : le texte du fichier ressemble aux documents du dossier (cosinus pondéré IDF) | 4,0 |
| Choix passés : fichiers aux noms proches rangés ici | 3,0 |
| Ressemblance du nom avec le dossier, ses parents, ses fichiers (pondération IDF) | 3,0 |
| Contenu ↔ dossier : les mots du texte apparaissent dans le nom du dossier ou de ses fichiers | 3,0 |
| Choix passés : fichiers au contenu proche rangés ici | 2,5 |
| Type de fichier (dossier « Photos » pour une image, dossier plein de PDF…) | 0,9 |
| Extension apprise | 0,8 |
| Usage fréquent ou récent | ≤ 0,9 |

La source pèse le plus : **un seul rangement** depuis une page suffit pour que le fichier suivant de cette page propose le même dossier en premier. La clé `page:` garde l'hôte, le chemin et les paramètres stables de la page d'origine (`moodle.hec.fr/course/view.php?id=42`), ce qui distingue deux cours d'un même site.

Tout est local et prend quelques millisecondes. L'index (`scan.rs`) lit les **noms** des dossiers et des fichiers. Les projets de code (`.git`, `package.json`…) sont proposés mais pas parcourus ; les jonctions et liens ne sont jamais suivis ; les fichiers OneDrive « à la demande » ne sont jamais lus (cela les téléchargerait).

## Lecture du contenu (`extract.rs`, `content.rs`, `deep.rs`)

- **Le fichier qui arrive** : son texte est lu en parallèle de l'analyse (PDF via `pdf-extract`, Office et OpenDocument via un lecteur ZIP/DEFLATE maison, texte, HTML, RTF). Si la lecture tient en 350 ms, la fenêtre s'ouvre directement avec les propositions qui en tiennent compte ; sinon elle s'ouvre tout de suite et se met à jour à la fin de la lecture, sans changer un choix que l'utilisateur aurait déjà fait.
- **Les dossiers** : en arrière-plan, 6 documents récents par dossier sont lus pour en tirer une « signature » de mots-clés (`content-cache.json`, relu seulement si un fichier change ; nouvelle passe toutes les 30 min). Première passe sur le PC de Jean : 65 dossiers décrits, 299 documents, environ 2 minutes.
- **Les documents sensibles** (IBAN, n° de sécu, carte bancaire, mots-clés) détectés dans le texte ne laissent aucun mot-clé dans l'historique.
- Rien de tout cela ne quitte le PC.

## Données (dossier `%APPDATA%\app.landing.desktop`)

| Fichier | Contenu |
|---|---|
| `settings.json` | Réglages, écrits de façon atomique |
| `history.jsonl` | Un événement par ligne, en ajout seulement ; une annulation ajoute une ligne. L'apprentissage est recalculé depuis ce fichier au démarrage. |
| `queue.json` | Fichiers mis de côté, retrouvés au redémarrage |
| `content-cache.json` | Mots-clés des documents déjà lus (signatures des dossiers) |
| `landing.log` | Journal technique (aucun contenu de fichier) |

## Développer

```powershell
npm install                  # une fois (CLI Tauri)
cargo test -p landing-core   # tests du cœur
npx tauri dev                # lance l'app avec rechargement
npx tauri build              # installeur NSIS dans target/release/bundle
```

Aperçu de l'interface sans Rust : servir `ui/` (par exemple `python -m http.server`) et ouvrir `popup.html?mock=single|batch|installer|dup|welcome` ou `history.html?mock=1`.
