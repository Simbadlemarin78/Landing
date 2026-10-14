# Landing : spécification produit

> Chaque téléchargement rangé et bien nommé en un clic, au moment où il arrive,
> et tes documents sensibles ne quittent jamais ton PC.

Validée avec Jean le 10 octobre 2026, à l'issue d'un « grill » produit en 26 questions.

## Pour qui

- Un **vrai produit payant**, robuste, pour le grand public. Prix très bas : tous ceux pour qui l'app règle un problème.
- Cible payante prioritaire : **freelances et indépendants** (factures, devis, contrats). Testeurs gratuits de la V1 : étudiants (HEC).
- **Windows d'abord**, Mac possible plus tard. Interface en **français et anglais** dès la V1.
- Nom de travail : **Landing**. Le nom définitif sera choisi et vérifié avant la publication sur le Store.

## Périmètre du produit final

1. Les nouveaux téléchargements (V1).
2. Le grand ménage de ce qui traîne déjà dans Téléchargements.
3. Le Bureau et les captures d'écran.

Hors périmètre : réorganiser tout le PC. C'est un autre produit, et c'est là que les gens ont peur de perdre leurs fichiers.

## L'expérience

| Sujet | Décision |
|---|---|
| Apparition | Petite fenêtre en bas à droite, en **moins de 0,5 s**, qui ne vole jamais le focus clavier. Le nom nettoyé est pré-rempli : on peut ranger sans attendre l'IA. |
| Clavier | Entrée valide la première proposition, 1/2/3 changent de dossier, Échap = plus tard. |
| Ignorée | Au bout de 30 s (décompte visible, mis en pause au survol), le fichier passe dans la file « à ranger », accessible depuis l'icône de la zone de notification. |
| Plusieurs fichiers | Une seule fenêtre avec une liste ; chaque fichier se range après un coup d'œil sur sa proposition, ou part à la corbeille (« Supprimer », touche Suppr). Pas de « Tout ranger » : retiré le 11 octobre, jugé trompeur et dangereux à l'usage. |
| Dossiers | **Les vrais dossiers de l'utilisateur** (Documents, Bureau, Images, OneDrive, Dropbox…), aucune arborescence imposée. Trois propositions classées, plus un nouveau dossier quand rien ne colle, plus « Parcourir ». Chaque proposition affiche sa raison (« Même site : edf.fr »). |
| Noms | Convention fixe en français : le sujet, puis la date *du document* (jamais celle du téléchargement). Trois propositions IA (version Pro) qui varient en niveau de détail, en moins de 2 s. |
| Apprentissage | Le classement s'améliore à chaque choix. Après 3 choix identiques, une règle automatique est proposée (V1.1). Jamais d'automatisme sans accord, et chaque rangement automatique se notifie avec « Annuler ». |
| Sécurité | Jamais d'écrasement (`Facture (2).pdf`), jamais de suppression sans clic explicite (et seulement vers la corbeille). Historique consultable « Où sont partis tes fichiers », avec recherche et annulation pendant 30 jours. |
| Fichier ouvert | « Ranger et ouvrir » ; si le fichier est verrouillé par une autre application, nouvel essai automatique dès qu'il est libéré. |
| Cas particuliers | Installeurs : lancer puis corbeille, ou ranger. Archives : extraire et ranger, l'archive part à la corbeille. Doublons : signalés (« tu l'as déjà dans… »). |
| Première ouverture | Bienvenue, puis essai immédiat sur les 5 derniers téléchargements. |

## Confidentialité

- L'arborescence de l'utilisateur **ne quitte jamais le PC** : le choix des dossiers est 100 % local.
- Pour les noms IA (Pro), seul un extrait du contenu part, vers une API qui ne conserve rien, avec un consentement clair.
- Les fichiers sensibles (IBAN, numéro de sécurité sociale, carte bancaire, pièce d'identité, fiche de paie…) sont détectés **localement** : rien n'en sort, ils sont nommés à partir des métadonnées seulement.

## Modèle économique

- **Gratuit et illimité** : tout ce qui est local (dossiers proposés, noms nettoyés, historique, annulation). Cela ne coûte rien à faire tourner.
- **Pro à 14,99 € par an** : les noms intelligents par IA, en illimité avec une limite d'usage raisonnable.
- Option « ma propre clé API », accessible même en version gratuite.
- Objectif à 12 mois : un revenu d'appoint, avec un vrai revenu comme ambition.
- Acquisition : Microsoft Store, vidéos avant/après, building in public.

## Découpage

- **V1 (testeurs)** : surveillance, fenêtre, dossiers proposés, noms, détection des fichiers sensibles, historique et annulation, doublons de nom, « Ranger et ouvrir », installeurs, archives et doublons de fichiers, première ouverture, FR/EN.
- **V1.1** : règles automatiques proposées après 3 choix identiques. *(Fait le 11 octobre 2026, avec la lecture des images et PDF scannés par l'OCR de Windows.)*
- **V2 (lancement public)** : paiement et Pro (noms IA via un serveur relais), Microsoft Store, Bureau et captures d'écran, grand ménage de l'existant.

## Critères de succès de la V1

- Le dossier Téléchargements est vide chaque soir.
- Au moins 70 % des fichiers sont rangés en un clic sur la première proposition (mesuré dans l'historique : `choice == 0`).
- La fenêtre apparaît en moins de 0,5 s ; les noms IA en moins de 2 s.

## État au 11 octobre 2026

| Fonction | État |
|---|---|
| V1 complète (fenêtre, dossiers, noms, sensibles, historique, annulation, doublons, installeurs, archives, FR/EN) | Fait, testé sur le PC de Jean |
| Lecture du contenu (PDF, Office, OpenDocument, texte) et des dossiers | Fait |
| Lecture des images et PDF scannés (OCR de Windows, local) | Fait |
| Mémoire de la source (même page, même site ; messageries comptées peu) | Fait |
| Règles automatiques (V1.1) | Fait |
| Mesure du taux de première proposition (historique) | Fait |
| Réglages (pause, démarrage, délai, langue, lecture des dossiers, OCR, dossiers où ranger) | Fait |
| Grand ménage de Téléchargements | Fait (les 150 plus récents par passe ; propositions recalculées après chaque rangement) |
| Titres lus dans les documents (en-têtes, auteurs, débris d'OCR écartés) | Fait (0.2.2) |
| Aperçu du document dans la fenêtre de rangement (Espace) : pages d'un PDF, image, texte, contenu d'une archive | Fait (0.2.3) |
| Ouvrir un dossier proposé dans la fenêtre (→) : descendre dans ses sous-dossiers, en créer un, puis ranger | Fait (0.2.4) |
| Premières propositions justes, banc d'essai sur l'historique de Jean | 69 % (48 % en 0.2.1) ; objectif 70 % |
| Installeur Windows (NSIS, par utilisateur) | Fait, non signé |
| Noms IA (Pro), paiement, Microsoft Store, Bureau et captures | À faire (V2) |
