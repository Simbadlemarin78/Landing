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

- **`landing-core` n'a aucune dépendance.** Toute l'intelligence (moteur de dossiers, noms, détection des fichiers sensibles, déplacements sûrs) compile et se teste en quelques secondes, sur n'importe quelle machine, sans Windows ni interface. C'est la partie qui doit être juste ; elle porte 77 tests.
- **`src-tauri` reste mince.** Il branche le cœur sur le système : surveillance du dossier, fenêtres, icône, fichiers de données. Les appels Win32 sont isolés dans `platform.rs`, ce qui facilitera un portage Mac.
- **`ui/` sans framework ni bundler.** Deux fenêtres (rangement ; historique, règles et réglages), chargées localement : du JavaScript moderne en modules suffit, démarre instantanément et se vérifie avec `// @ts-check`. Un faux cœur (`ui/js/mock.js`) permet de travailler l'interface dans un navigateur (`popup.html?mock=batch`).

## Le trajet d'un téléchargement

1. **`watcher.rs`** reçoit les notifications du système sur le dossier Téléchargements, plus un balayage toutes les 20 s par sécurité. Il ignore les fichiers temporaires des navigateurs (`.crdownload`, `.part`…) et attend que le fichier soit complet : renommage final du navigateur, ou taille stable si le fichier a été créé directement. Les fichiers déjà présents au démarrage ne sont jamais proposés spontanément.
2. **`state.rs › analyze`** lit le site d'origine (flux `Zone.Identifier` écrit par Windows), propose des noms (`naming`), vérifie la sensibilité (`sensitive`) et interroge le moteur (`engine`). La recherche de doublon (comparaison octet par octet des fichiers de même taille) est faite ensuite, en arrière-plan, pour ne pas retarder la fenêtre.
3. **`enqueue`** ajoute le fichier à la file, met à jour l'icône et émet `queue-changed`.
4. **`ui/js/popup.js`** relit la file, dessine, mesure la hauteur et demande `popup_show`. La fenêtre, préchargée et cachée depuis le démarrage, s'affiche via `SetWindowPos(… SWP_NOACTIVATE)` : elle apparaît au premier plan **sans prendre le clavier**.
5. **`commit_item`** déplace avec `move_no_clobber` (jamais d'écrasement, repli copie vérifiée entre disques), puis `AppCore::record_success` enregistre l'historique, nourrit l'apprentissage et met à jour l'index. Si c'est le 3e rangement identique, une règle est proposée (voir plus bas).

## Règles automatiques (`rules.rs`, V1.1)

- **Proposition** : après un rangement à la main, `rules::propose` regarde les fichiers semblables déjà rangés : même page ou même site (jamais une messagerie ni un hébergeur de partage : tout y transite), ou même mot distinctif dans le nom avec la même extension. Si les 3 derniers (et jusqu'aux 6 derniers) sont tous allés dans ce dossier, la fenêtre demande « Les ranger là automatiquement ? ». Un refus est mémorisé.
- **Application** : à l'arrivée d'un fichier, `rules::matching` cherche une règle active ; si deux règles mènent à deux dossiers différents, on ne devine pas et la fenêtre s'ouvre. Jamais pour un installeur, une archive ou un doublon. Le contenu est lu (jusqu'à 4 s) pour bien nommer, puis le fichier est rangé et une notification discrète s'affiche avec « Annuler ».
- **Annuler** un rangement automatique remet le fichier dans Téléchargements **et met la règle en pause** : l'utilisateur n'était pas d'accord.
- Les règles se gèrent dans la fenêtre principale (onglet Règles) : pause, suppression.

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
| Un « frère » dans le dossier : long début de nom commun (`m09mm1cb` près de `m09mm1e`, `DM16_corr` près de `DM16`) | 1,5 |
| Grande famille : « devis », « billet », « ordonnance »… vers un dossier Administratif, Voyages, Santé (poids propre à chaque famille) | 1,6 |
| Type de fichier (dossier « Photos » pour une image, racine Musique pour un MP3, dossier plein de PDF…) | 0,9 |
| Extension apprise | 0,8 |
| Dates : l'année du document tombe dans celle du dossier (« Prépa 2022-2025 ») ; départage seulement | 0,6 |
| Usage fréquent ou récent | ≤ 0,9 |

Le **titre du document** (déclaré ou déduit du texte) s'ajoute aux mots du nom sans jamais les diluer : pleinement quand le nom ne dit rien (`m09mm1cb.pdf`, `WhatsApp Image…`, `TD_MSA_01`), en appoint sinon ; ses mots de genre (« corrigé », « exercices », « concours ») sont écartés, ils rapprocheraient de trop de dossiers. Les années viennent du nom, puis du titre, puis du texte (les plus citées).

Garde-fous, tous issus d'essais sur de vrais téléchargements :

- **Habitude bornée** : la fréquence et la récence d'un dossier valent au plus la moitié de leur poids, et seulement pour un dossier déjà bien indiqué ; elles départagent, elles ne renversent pas un écart d'indices (le dernier dossier utilisé ne doit pas tout attirer).
- **Mots d'appareil et années** (`WhatsApp`, `IMG`, `Capture`, `page`, `drive`, `2024`) pèsent peu dans la comparaison des noms : un scan WhatsApp suit son contenu, pas le dossier plein de photos WhatsApp.
- **Messageries et outils en ligne** (Yahoo Mail, Gmail, Discord, WeTransfer, ilovepdf, Canva, ChatGPT…) : la source compte peu et ne donne ni nom ni dossier.
- **Dossiers fabriqués** (espaces de travail datés `2026-10-10/…`, `Page_files` d'une page enregistrée, identifiants) : jamais proposés tant que l'utilisateur n'y a rien rangé lui-même. Les conteneurs (« Documents » dans OneDrive) sont atténués comme les racines.
- **Copies d'un même dossier** (Bureau local et Bureau dans OneDrive) : une seule proposition — celle déjà utilisée, sinon la plus active, sinon la copie locale. Une vieille copie d'un dossier déplacé (même nom, 60 % de fichiers en commun) compte comme copie.
- **Racines et fourre-tout** : leur ressemblance de contenu compte moitié (« Documents » mêle tous les sujets), sauf la racine Musique, Images ou Vidéos pour un fichier de ce type.
- **Dates** : seules, elles ne désignent rien ; un document plus récent que la période du dossier est pénalisé, un plus ancien (annales) non.
- **Dossier ouvert dans la fenêtre** (`list_folder`, flèche › ou touche →) : les sous-dossiers d'une proposition, lus sur le disque, le plus probable pour ce fichier en tête (`engine::rate_folders`, indices ≥ 0,6) ; un sous-dossier à créer n'est créé qu'au rangement. Le dossier finalement choisi est appris comme n'importe quel rangement.
- **Fichiers en attente** : après chaque rangement, leurs propositions sont recalculées en arrière-plan (un dossier créé, une habitude prise profitent au fichier suivant du grand ménage).

La source pèse le plus : **un seul rangement** depuis une page suffit pour que le fichier suivant de cette page propose le même dossier en premier. La clé `page:` garde l'hôte, le chemin et les paramètres stables de la page d'origine (`moodle.hec.fr/course/view.php?id=42`), ce qui distingue deux cours d'un même site.

Tout est local et prend quelques millisecondes. L'index (`scan.rs`) lit les **noms** des dossiers et des fichiers. Les projets de code (`.git`, `package.json`…) sont proposés mais pas parcourus ; les jonctions et liens ne sont jamais suivis ; les fichiers OneDrive « à la demande » ne sont jamais lus (cela les téléchargerait).

## Lecture du contenu (`extract.rs`, `content.rs`, `deep.rs`)

- **Le fichier qui arrive** : son texte est lu en parallèle de l'analyse (PDF via `pdf-extract`, Office et OpenDocument via un lecteur ZIP/DEFLATE maison, texte, HTML, RTF). Si la lecture tient en 350 ms, la fenêtre s'ouvre directement avec les propositions qui en tiennent compte ; sinon elle s'ouvre tout de suite et se met à jour à la fin de la lecture, sans changer un choix que l'utilisateur aurait déjà fait.
- **Les dossiers** : en arrière-plan, 8 documents récents par dossier sont lus pour en tirer une « signature » de mots-clés (`content-cache.json`, relu seulement si un fichier change ; nouvelle passe toutes les 30 min). Première passe sur le PC de Jean : 65 dossiers décrits, 299 documents, environ 2 minutes.
- **Images et PDF scannés** (`ocr.rs`) : reconnaissance de texte intégrée à Windows (`Windows.Media.Ocr`, langues du profil), PDF rendus par `Windows.Data.Pdf` (3 premières pages). Seulement pour le fichier qui arrive : trop lent pour indexer des centaines de fichiers. Désactivable dans les réglages.
- **Texte remis d'aplomb** (`text::compose`) : accents décomposés des PDF faits sur Mac (`e` + accent), ligatures (`ﬁ`), chiffres de police privés : sans cela « Mathématiques » se coupait en deux mots.
- **Titres** (`naming::title_from_text`) : ligne courte du début, sauf en-tête d'établissement (« Lycée Victor-Hugo »), auteur ou signature (prénoms connus), adresse, durée d'épreuve, intertitre (« Partie I », « 1) »), ligne coupée, débris de reconnaissance de texte (`2MXvDEF,ocssA'`). Un titre déclaré dans les propriétés n'est gardé que si la moitié de ses mots est dans le texte. Un nom-code (`TD MSA 01 GYR`, `DM10`) devient « code - titre ».
- **Reconnaissance de texte** : on n'en garde rien si le texte n'a pas l'air d'un document (12 mots lisibles pour une image, 8 pour un scan, deux tiers de mots plausibles) : une photo de panneau ne donne plus de nom absurde.
- **Aperçu** (`preview.rs`, bouton œil ou touche Espace dans la fenêtre de rangement) : la fenêtre s'élargit vers la gauche et montre les 3 premières pages d'un PDF (rendues par `Windows.Data.Pdf`, scans compris), l'image réduite, le début du texte d'un document Office, la liste des fichiers d'une archive, ou à défaut la vignette de l'Explorateur. Calculé à la demande, gardé en mémoire pour les 8 derniers fichiers, jamais écrit sur le disque ; l'aperçu du fichier suivant est préparé pendant qu'on regarde celui-ci.
- **Les documents sensibles** (IBAN, n° de sécu, carte bancaire, mots-clés) détectés dans le texte ne laissent aucun mot-clé dans l'historique.
- Rien de tout cela ne quitte le PC.

## Données (dossier `%APPDATA%\app.landing.desktop`)

| Fichier | Contenu |
|---|---|
| `settings.json` | Réglages, écrits de façon atomique |
| `history.jsonl` | Un événement par ligne, en ajout seulement ; une annulation ajoute une ligne. L'apprentissage est recalculé depuis ce fichier au démarrage. |
| `queue.json` | Fichiers mis de côté, retrouvés au redémarrage |
| `content-cache.json` | Mots-clés des documents déjà lus (signatures des dossiers) |
| `rules.json` | Règles automatiques acceptées, et propositions refusées |
| `landing.log` | Journal technique (aucun contenu de fichier) |

## Développer

```powershell
npm install                  # une fois (CLI Tauri)
cargo test -p landing-core   # tests du cœur
npx tauri dev                # lance l'app avec rechargement
npx tauri build              # installeur NSIS dans target/release/bundle
```

Aperçu de l'interface sans Rust : servir `ui/` (par exemple `python -m http.server`) et ouvrir `popup.html?mock=single|batch|installer|dup|welcome|rule|rule1|auto` ou `history.html?mock=1#history|rules|settings`.

## Mesurer la qualité

Hors de l'app, un banc d'essai rejoue l'historique réel contre le moteur (index des noms reconstitué, sans contenu des fichiers ni données personnelles dans le dépôt) : chaque rangement passé, avec ce que le moteur savait à ce moment-là ; puis chaque document déjà rangé, comme s'il venait d'arriver. Octobre 2026, PC de Jean : 69 % de premières propositions justes sur l'historique (contre 48 % en 0.2.1), 60 % sur les documents rejoués (80 % dans les trois premières).

L'onglet Historique affiche, sur 30 jours, la part des fichiers rangés sur la **première** proposition (critère de succès de la V1 : 70 %), avec la répartition 1re proposition / 2e-3e / nouveau dossier / ailleurs, et le nombre de fichiers rangés par des règles. Calcul : `History::stats` (champ `choice` de chaque entrée : 0, 1, 2, -1 Parcourir, -2 nouveau dossier, -3 corbeille, -4 règle).
