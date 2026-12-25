# Playlists, musique et installation des extensions

> Refonte du 17 décembre 2026 : la musique s'ouvre sur les albums, chaque titre mène
> à son artiste et à son album, lecteur plein écran avec paroles et file. Elle remplace le [jalon du 29 octobre](https://github.com/maelmoreau21/Aether/blob/98dc878/docs/archive/ux/UX_MUSIC_2026_10_29.md).
> Parcours navigateur : `npm run test:music-ui` (API synthétique).

## Utilisation

La page **Playlists** rassemble films, séries et morceaux. Le propriétaire peut
renommer, ajouter, retirer et réordonner les éléments. Les films et séries ouvrent
leur parcours existant ; « Lire les titres musicaux » lance les morceaux dans le
lecteur global. L'enchaînement automatique d'une liste mêlant vidéo et musique
n'est pas fourni.

**Playlists automatiques.** Par défaut, les films, les séries et les morceaux marqués d'un
cœur sont rassemblés dans trois playlists en lecture seule, « Films favoris », « Séries
favorites » et « Titres favoris » (`auto-favorites-film`, `auto-favorites-series`,
`auto-favorites-music`). Elles sont calculées à
chaque consultation, propres au compte, et n'accordent aucun accès : les droits de
bibliothèque et le contrôle parental s'appliquent comme dans le catalogue. Chaque
compte peut les désactiver dans **Paramètres → Affichage → Playlists automatiques**
(préférence `autoPlaylists`, activée tant qu'elle n'est pas mise à `false`).

**Sans accès à la musique.** Un compte qui n'a aucune bibliothèque musicale ne voit
ni la recherche de morceaux, ni « Lire les titres musicaux », ni le libellé musique
dans la page Playlists.

Les playlists sont privées par défaut. Dans **Administration → Général**,
l'administrateur peut autoriser le partage nominatif et la visibilité publique.
« Publique » signifie uniquement visible par les comptes connectés : aucun accès
anonyme. Le partage ne donne jamais accès à une bibliothèque interdite. Les
destinataires consultent sans modifier. Désactiver une politique retire l'accès
correspondant sans supprimer les listes du propriétaire.

La page **Musique** s'ouvre sur les albums ; artistes, morceaux et favoris sont les autres
vues. Albums, artistes et morceaux arrivent dans un ordre tiré au hasard à chaque visite,
conservé au défilement et au retour arrière. Les favoris sont classés du plus récent au
plus ancien. La vue, l'album, l'artiste, la recherche et la bibliothèque sont dans l'adresse :
« Précédent » retrouve la liste et sa position. Les listes se chargent au défilement.

Le lecteur musical reste actif pendant la navigation : file des titres suivants
(réordonnable), précédent/suivant, aléatoire réversible, répétition, volume et
commandes Media Session selon le navigateur. La pochette ouvre le lecteur plein écran.
Il se retire dans l'administration : le son est mis en pause et la file retrouvée au
retour. La file en mémoire contient au maximum 500 titres ; elle est effacée à la
déconnexion et n'est pas une sauvegarde persistante.
La vidéo et la musique ne sont pas lancées simultanément intentionnellement.
Le décodage reste natif, sans transcodage serveur ni conversion des canaux.

**Photos des artistes.** Dans l'ordre : l'image choisie par un administrateur, puis
`artist.jpg` ou `folder.jpg` dans le dossier de l'artiste, puis celle trouvée par une
extension déclarant `artists.images` (Deezer). La recherche se fait en arrière-plan quand
un artiste est affiché ; sans photo, ses initiales remplacent l'image. La pochette d'un
album n'est jamais utilisée comme portrait.

**Titres absents de la bibliothèque.** Avec une extension déclarant `music.online` (Audius), la
recherche de la page Musique montre sous vos morceaux ceux que le service propose. Ils se lisent
et s'ajoutent à la file comme les autres, avec un lien vers leur page d'origine. Ils ne rejoignent
pas la bibliothèque : ni favoris, ni playlists, ni paroles, ni statistiques. Le son passe par le
Core, sans copie ni conversion ; quelques longs mixes ne permettent pas d'avancer dans le titre. Les mots recherchés sont envoyés au service. Un compte sans
bibliothèque musicale, ou dont le contrôle parental refuse les contenus non classés, n'y a pas accès.

**Corriger les informations.** Un administrateur modifie un morceau (menu •••), un album
ou un artiste (crayon de leur page) : titre, artiste, album, numéros, pochette, photo.
Les corrections vivent dans la base d'Aether : les fichiers audio ne sont jamais écrits,
un nouveau scan les conserve et « Rétablir » rend les informations des fichiers. Renommer
un artiste vaut pour tous ses albums et ses participations (« X feat. Y »).

Les paroles proviennent du scan : métadonnées intégrées reconnues, ou fichier
UTF-8 `.lrc` puis `.txt` portant le même nom que le morceau. Limite : 32 Kio.
Un nouveau scan actualise leur copie en base. Les paroles LRC sont synchronisées : la
ligne chantée reste centrée, toucher une ligne y déplace la lecture, et un défilement
manuel suspend le suivi quelques secondes. Le texte simple est affiché sans
synchronisation. Aucun fournisseur de paroles
en ligne n'est ajouté ; l'absence de paroles est indiquée.

## Contrat HTTP

Toutes ces ressources exigent une session ; les mutations exigent également le
jeton CSRF. Les routes historiques `/api/v1/lists` restent compatibles.

| Route | Contrat |
| --- | --- |
| `GET /api/v1/lists` | Listes possédées ou autorisées, visibilité et propriété, maximum 500 |
| `GET /api/v1/lists/{id}` | `items` historiques et `entries` mixtes autorisées ; partages visibles au propriétaire |
| `GET /api/v1/playlists/policy` | Autorisation globale du partage et des listes publiques |
| `GET/PUT /api/v1/admin/playlists/policy` | Politique ; modification réservée à l'administrateur |
| `GET /api/v1/playlists/recipients?q=…` | Recherche de comptes actifs, minimum 2 caractères, maximum 20 résultats |
| `PUT /api/v1/playlists/{id}/settings` | `name`, `visibility` (`private/shared/public`), `userIds` (maximum 50) |
| `PUT/DELETE /api/v1/playlists/{id}/music/{track}` | Ajout/retrait propriétaire avec contrôle de bibliothèque |
| `PUT /api/v1/playlists/{id}/order` | Réordonnancement transactionnel, identifiants typés, doublons refusés |
| `GET /api/v1/music`, `/albums`, `/artists` | `library`, `q`, `album`, `artist`, `limit`, `offset` ; `seed` (64 caractères) tire un ordre aléatoire stable d'une page à l'autre ; `favorite=true` pour les morceaux aimés ; `/artists` indique `imageUrl` et `picturesPending` tant que des photos sont recherchées |
| `GET /api/v1/music/online?q=…` | Titres des services en ligne (2 à 256 caractères) : `providers` avec `name`, `failed` et `items` ; liste vide sans extension |
| `GET /api/v1/music/online/{service}/{id}/content`, `/cover` | Son (plages acceptées) et pochette relayés par le Core |
| `GET /api/v1/music/tracks/{id}` | Métadonnées autorisées du morceau, `favorite`, `edited` |
| `PUT/DELETE /api/v1/music/tracks/{id}/favorite` | Cœur du compte courant, `204` |
| `GET /api/v1/music/artists/image?name=…` | Photo d'un artiste visible par le compte |
| `PUT /api/v1/admin/music/metadata` | `selection` (`{track}`, `{album, artist, library?}` ou `{artist, library?}`) et `changes` (`title`, `artist`, `album`, `albumArtist`, `trackNumber`, `discNumber`) ou `reset: true` ; retourne `{updated}` ; administrateur |
| `PUT /api/v1/admin/music/cover?track=…` ou `?album=…&artist=…` | Pochette PNG, JPEG ou WebP, 12 Mo au plus ; administrateur |
| `PUT/DELETE /api/v1/admin/music/artists/image?name=…` | Photo choisie ; `DELETE` revient à la photo automatique, puis la masque ; administrateur |
| `GET /api/v1/music/tracks/{id}/lyrics` | `text` et `source` (`library/unavailable`), mêmes autorisations |

Une playlist contient au maximum 1 000 éléments. Les autorisations des médias et
les restrictions du compte sont revérifiées lors de la consultation et du flux.
Les migrations 0039 existent pour SQLite et PostgreSQL ; elles conservent les
listes existantes en visibilité privée.

## Extensions

L'interface propose **Installées**, **Catalogue**, **Dépôts**. Ajouter l'URL HTTPS
du manifeste d'un dépôt, approuver explicitement son éditeur après vérification,
puis installer depuis Catalogue. Le nom du dépôt est facultatif. L'installation
reste désactivée jusqu'à configuration, attribution des permissions et activation.
Voir [le contrat des dépôts](EXTENSION_REPOSITORIES.md).

L'installation manuelle est réservée aux fichiers du serveur, sans formulaire
d'envoi de paquet dans l'interface. Configurer `MEDIA_EXTENSION_IMPORT_DIR` avec
un dossier administré localement, contenant les paquets signés `*.package.json`.
Les éditeurs doivent déjà être approuvés ou figurer explicitement dans
`trusted-publishers.json`, un tableau de `{ "id": "éditeur", "publicKey":
"clé publique Ed25519 base64" }`. Ne jamais y placer de clé privée.

L'import au démarrage vérifie signature, empreinte et ABI : maximum 32 paquets,
32 éditeurs et 400 000 octets par fichier. Il n'accorde aucune bibliothèque,
n'active rien et ne remplace ni une installation ni une clé existante. Un éditeur
révoqué n'est pas réapprouvé par réimport. Une configuration d'import invalide
fait échouer ce démarrage explicitement. Les fichiers restent en place : retirer
aussi le paquet du dossier pour éviter sa réinstallation après désinstallation.
Les DLL et paquets Jellyfin ne sont pas compatibles.

## Vérifications du 22 octobre 2026

- Vitest : 96 tests passés ; Svelte : zéro erreur et avertissement ; lint et build statique passés.
- `cargo clippy --locked --workspace --all-features --all-targets -j 1 -- -D warnings` : passé ; format appliqué.
- Tests produit existants : cinq passés ; test ciblé des playlists mixtes passé avec le parcours navigateur activé.
- `cargo test --locked -p aether-core --test extensions signed_file_import -- --test-threads=1` : import signé vérifié, un test passé.
- `cargo test --locked -p aether-core --lib product_tests::mixed_playlists -- --test-threads=1` avec `MEDIA_TEST_PLAYLIST_BROWSER=1` et le build Web présent : passé.
- Scan musical avec paroles et contrat Range : test ciblé passé. Workflow validé par actionlint.

Chrome réel 155.0.8059.85, Core/SQLite et comptes jetables : lecture Opus
synthétique, passage au titre suivant, paroles, navigation persistante, partage,
filtrage des bibliothèques, refus anonyme, révocation et interface mobile vérifiés.
Le test mesure aussi un signal PCM synthétique ; il ne prouve pas une sortie
audio physique multicanal. Rapport et captures :
preuves locales (`docs/evidence/2026-10-22/playlists/local/report.json`).
Le workflow CI reprend ce scénario mais aucune nouvelle CI distante n'a été
lancée ici. Aucun déploiement, push, test NAS, fournisseur distant, nouveau test
PostgreSQL réel ou validation Edge de ces nouveautés n'est revendiqué.
