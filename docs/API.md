# Garantie de stabilité de `/api/v1` (1.0)

À partir de la 1.0, `/api/v1` suit SemVer : pas de suppression, de renommage ni de
changement de sens d'un champ ou d'une route **stable** dans la série 1.x ; les
ajouts de champs et de routes restent possibles (les clients ignorent les champs
inconnus). Un changement cassant attend `/api/v2`.

**Stable** : authentification et sessions (`/auth`, `/me`, `/account`), catalogue et
fiches (`/catalog`, `/works`, `/libraries`, `/assets` dont lecture, sous-titres et
HLS, `/progress`, `/playlists`, `/lists`, `/music`, `/requests`, `/reports`,
`/preferences`, `/parties`, `/health`, `/server`).

**Non figé (expérimental, peut changer sans préavis de version majeure)** :
- `/api/v1/experiment/*`, `/mse`, `/shaka`, `/audio-seek-policy.js` : bancs d'essai P0 ;
- `/api/v1/demo/*` et `GET /api/v1/config` en mode `localhost-fixtures` : fixtures de démonstration ;
- `/api/v1/admin/*` : contrat de la console d'administration, couplé à l'interface
  embarquée du même Core (sans garantie pour des outils tiers) ;
- `/api/v1/nodes`, `/api/v1/extensions`, `/api/v1/integrations`, `/api/v1/remote` :
  protocole Core ↔ Node et extensions, versionnés avec le Core
  ([EXTENSIONS_API.md](EXTENSIONS_API.md)) ;
- tout champ ou route décrit ci-dessous comme « expérimental » ou « banc ».

Le reste de ce document est un historique chronologique des jalons : en cas de
contradiction, la section la plus récente et les documents liés font foi.

> Moteur de tâches (25 octobre 2026) : API administrateur persistante `GET/POST /api/v1/admin/tasks/jobs`, détail `GET /api/v1/admin/tasks/jobs/{id}` et contrôles `POST /api/v1/admin/tasks/jobs/{id}/{pause|resume|cancel}`. Session administrateur et CSRF pour les mutations ; catégories scan/analyze/prepare/image et cibles inventoriées. Contrat, limites et validation : [tâches distribuées](DISTRIBUTED_TASKS.md).

> Connexion d’appareils par QR code (5 novembre 2026) : voir [sessions](LOCAL_SESSIONS.md#connexion-par-qr-code--5-novembre-2026).
> `POST /api/v1/auth/device/start` crée une demande de cinq minutes et renvoie
> `{secret,code,expiresIn,url,qrWidth,qrModules}` (modules booléens du QR, sans bordure).
> `POST .../poll` avec `{secret}` renvoie `{status:"pending"}` ou
> `{status:"authenticated",user,csrfToken}` et un cookie de session HttpOnly.
> `POST .../inspect` avec `{code}` renvoie `{device}` ; `POST .../approve` avec
> `{code}` confirme explicitement et renvoie `204`. Ces deux routes exigent session
> locale **ou SSO** et CSRF ; toutes exigent une origine autorisée. Erreurs : `400`
> entrée invalide, `401/403` session/CSRF/origine/droits, `404` code invalide ou déjà
> approuvé, `410` demande expirée ou consommée, `429` quota. Aucun secret dans l’URL.

> Parcours du 3 novembre 2026 : [sous-titres manuels](OPENSUBTITLES.md),
> [images de chapitres](CHAPTER_IMAGES.md), [recommandations personnelles](RECOMMENDATIONS.md)
> et [notifications](NOTIFICATIONS.md). Chaque contrat précise ses routes,
> droits, données persistantes et limites de validation.

> Bibliothèques avec plusieurs dossiers/nœuds : [contrat du 22 octobre](LIBRARY_FOLDERS.md).
> Navigation par bibliothèque et images multiples : [contrat du 21 octobre](RESPONSIVENESS_AND_ARTWORK.md).

> Administration du 19 octobre 2026 : comptes [ADMIN_USERS.md](ADMIN_USERS.md),
> groupes et clés API [ADMIN_ACCESS.md](ADMIN_ACCESS.md), planifications
> [SCHEDULED_TASKS.md](SCHEDULED_TASKS.md), sauvegardes complètes
> [ADMIN_BACKUPS.md](ADMIN_BACKUPS.md) et récupération [BACKUP_RECOVERY.md](BACKUP_RECOVERY.md).
> Les contrats historiques ci-dessous ne décrivent pas ces nouvelles routes.

> Jalon OIDC (18 octobre 2026) : Code + PKCE S256, découverte/JWKS, identités
> issuer/subject et sessions Core communes aux deux modes Docker.
> Contrat, configuration et limites : [OIDC](OIDC.md). Les exclusions OIDC
> dans les jalons historiques ci-dessous ne décrivent plus ce parcours.

> Extension P1 affiches locales Films : inventaire séparé, route image avec
> session/droits et repli Web. État actuel : [LOCAL_FILM_POSTERS.md](LOCAL_FILM_POSTERS.md).
> Les mentions historiques « images différées » ci-dessous sont remplacées pour les affiches Films.

# API expérimentale du banc P0

`GET /api/v1/catalog?person=<nom>` filtre les films et séries accessibles par
nom exact d'acteur, réalisateur ou scénariste ; `offset`, `limit` et `count`
suivent le contrat du catalogue. Les homonymes peuvent être confondus en l'absence
d'identifiants personne dans les métadonnées historiques. Les portraits des
crédits `crewCredits` utilisent le même proxy par œuvre que ceux des acteurs.

Réglages locaux de bibliothèque, images admin, permissions de téléchargement et
contrôle parental étendu (21 octobre 2026) : [contrat et limites](LIBRARY_OPTIONS.md).

## Clarification du 16 octobre 2026

Contrat cible : chaque bibliothèque possède un Media Node et une racine explicite.
Le Node scanne/analyse et fournit son inventaire ; le Core gère catalogue SQLite
et permissions. Aucun endpoint de scan ou CRUD ajouté. Administration et droits
sur fixtures d'abord, scanner ensuite, un Node local unique en P1.
Voir [LIBRARIES_AND_SCANNER.md](LIBRARIES_AND_SCANNER.md).


**État courant du 16 octobre 2026 :** les routes catalogue, assets, streaming,
sous-titres et expériences ci-dessous exigent maintenant une session et la
permission de lecture des fixtures. Les anciens exemples sans cookie concernent
le banc isolé. Connexion, identité, déconnexion, cookies, erreurs et CSRF :
[LOCAL_SESSIONS.md](LOCAL_SESSIONS.md).

Base exacte par défaut : `http://127.0.0.1:3000`. Contrat du banc uniquement,
pas un contrat de sessions de lecture du futur produit. Pas de chemins disque
acceptés depuis HTTP ; quatre IDs initiaux, quatre remux par langue optionnels
et quatre fixtures représentatives optionnelles, tous explicites.

IDs représentatifs : `fixture-representative-mkv`, `fixture-representative-mp4`,
`fixture-representative-mkv-en`, `fixture-representative-mp4-en`. Même transport,
champ optionnel `representative: {expected_audio_language, expected_audio_channels, method}`
déclarant le cas du banc, jamais la compatibilité client. Profil vidéo 10 bits,
nombre de pistes et Opus FR 6/EN 2 canaux vérifiés au chargement ; un dossier
`representative` existant mais incomplet empêche le démarrage.
Ces variantes se chargent comme sources distinctes : le menu de remux 8 bits
n'est pas présenté comme un changement de piste 10 bits.

Le menu sous-titres utilise uniquement `video.textTracks`, pas le probe comme
preuve de rendu. Zéro piste native : menu désactivé et motif visible. Sinon,
il demande un mode `showing` exclusif ; cette branche reste NT sur les clients
actuels qui n'exposent aucune piste texte intégrée.

| Méthode et route | Résultat |
| --- | --- |
| GET `/api/v1/health` | 200 JSON `status=ok`, `mode=local-p0-bench` |
| GET `/api/v1/assets` | 200 tableau `{id,mime,probe:{streams,format},playback_status}` |
| GET `/api/v1/assets/{id}/content` | 200 fichier, 206 plage unique valide, 416 plage invalide |
| HEAD `/api/v1/assets/{id}/content` | 200 longueur/type/Accept-Ranges, corps vide |
| GET `/` et `/bench.js` | page et script du banc natif |

Le banc expose un sélecteur audio natif conditionnel basé uniquement sur
`HTMLMediaElement.audioTracks`. Désactivé si cette API est absente ou expose
moins de deux pistes ; message technique explicite. Un changement demandé
est journalisé sans être présenté comme une commutation réussie. Aucun nouvel
endpoint de remux/sélection à la volée, aucun média original modifié, aucun moteur MSE ajouté.

P0C ajoute quatre IDs dérivés optionnels : `fixture-mkv-fr`, `fixture-mkv-en`,
`fixture-mp4-fr`, `fixture-mp4-en`, sur les mêmes routes HEAD/GET/Range.
Leur descripteur contient `language_remux: {source_asset, language, source_audio_stream}`.
Langues BCP 47 `fr`/`en` déclarées pour ces fixtures seulement ; index source
1/2, puis audio index 1 dans chaque sortie. Aucun chemin disque public.
Le champ est absent pour les quatre assets initiaux. Le serveur charge les
remux seulement si le dossier de préparation existe ; un dossier partiel ou
une piste/ langue incompatible empêche le démarrage. Pas de scan à la demande.

La page garde les quatre sources initiales dans son menu et propose un choix
FR/EN par remux pour MKV/MP4 préparés. L'URL change réellement ; elle restaure
la position et l'état lecture/pause. Cela ne constitue pas une sélection
interne dans le conteneur. Contrat expérimental détaillé dans [P0C_AUDIO_SWITCHING.md](https://github.com/maelmoreau21/Aether/blob/98dc878/docs/archive/player-experiments/P0C_AUDIO_SWITCHING.md).

`playback_status=unverified-on-client` signifie que le serveur ne conclut jamais
à la compatibilité depuis le probe. Les résultats observés sont consignés dans
la matrice de compatibilité, pas transformés en autorisation Direct Play universelle.

Plages testées : fermées, suffixes, ouvertes, fin au-delà du fichier (bornée).
Range invalide, hors fichier, inversé, suffixe zéro ou multiple → 416 et
`Content-Range: bytes */taille`. Pas de multipart/byteranges. Les unités Range
autres que bytes et If-Range ne font pas partie des assertions de ce jalon.

Identifiant inconnu → 404 JSON `error=unknown_asset` ; fichier absent → 404
`asset_unavailable` ; cible canonique hors racine → 403
`asset_outside_fixture_root`. Host/Origin non autorisé ou cross-site → 403.
Méthode POST sur content → 405. Les rejets middleware/routage peuvent être sans
corps JSON. Aucun CORS permissif. Les probes sont effectués séquentiellement
au démarrage, jamais dans une requête HTTP ; un échec empêche le démarrage.

## Extension expérimentale P0C MSE

GET /mse et /mse.js : banc minimal, sans API produit. GET/HEAD
/api/v1/experiment/mse/{name} expose exclusivement video.mp4,
audio-fr.mp4, audio-en.mp4, fr-full.vtt, fr-forced.vtt, en-full.vtt,
dans le sous-dossier fixe mse/verified des fixtures ; aucun chemin accepté.
MIME video/mp4, audio/mp4, text/vtt ; Range/206/416 par le même streaming
borné64KiB. Inconnu404 unknown_experiment_asset ; absent/horsracine404
experiment_asset_unavailable. Host/Origin et refus cross-site applicables.
CSP media-src autorise aussi blob: pour MediaSource. Aucune donnée privée.
Chargement borné au clip synthétique12s ; pas de service de packaging à la volée.

## Extension Shaka/DASH P0C

GET /shaka et /shaka.js : banc synthétique. GET/HEAD
/api/v1/experiment/shaka/{name} autorise exactement manifest.mpd (application/dash+xml),
video.mp4 (video/mp4), audio-fr.mp4 et audio-en.mp4 (audio/mp4),
fr-full.vtt, fr-forced.vtt, en-full.vtt (text/vtt), depuis le dossier fixe dash.
shaka-player.compiled.js est le seul bundle autorisé, depuis vendor/shaka-5.2.13.
Pas de chemin disque, URL ou manifeste arbitraire accepté. Canonicalisation,
Host/Origin/cross-site, no-store et nosniff conservés. ServeFile par blocs64KiB,
Range206/416 ; inconnu404 unknown_experiment_asset, absent/horsracine404
experiment_asset_unavailable. Aucun packaging, téléchargement de dépendance
ou encodage à la requête. /mse reste inchangé.

### Paramètre expérimental safeMargin du banc Shaka

window.shakaBench.switchLanguage(language, safeMargin=0) accepte uniquement
0, 0.5, 1, 2 ou4 secondes ; langueFR/EN déjà disponible. Défaut0 des boutons
et des anciens tests conservé. Rejet explicite des autres valeurs, sans arrondir
ni augmenter la configuration de buffers. Aucun nouvel endpointHTTP. Le retour
API indique une demande, pas la preuve du signal ; celle-ci dépend du testPCM.


### Expérience de récupération après seek

GET /audio-seek-policy.js sert uniquement le contrôleur fixe du banc Shaka (JavaScript, même protection Host/Origin/CSP que le banc ; origine étrangère403). Aucun chemin fourni par le client. Option désactivée par défaut dans /shaka. État idle/recovering/error, erreur terminale sans boucle ; rechargement de la présentation après erreur. Le statut de récupération API ne prouve pas le signal audio. Voir [P0C_AUDIO_SEEK_RECOVERY.md](https://github.com/maelmoreau21/Aether/blob/98dc878/docs/archive/player-experiments/P0C_AUDIO_SEEK_RECOVERY.md).

## P1 local — contrat ajouté

GET /api/v1/config : {name,mode:"localhost-fixtures"}.
GET /api/v1/demo/media : {media:[{id,title,sources:[{id,audioTrackId,language,url,mime,tracks}],subtitles:[{id,language,label,url}]}],notice}.
Sources = copies mono-audio FR/EN des fixtures10bits, langue BCP47 explicite ;
tracks conserve les propriétés ffprobe (ISO fra/eng, index et champs techniques).
IDs de démo uniquement, aucune identité de catalogue persistant. Aucun nom de lecteur
imposé. Aucun chemin disque renvoyé. Absence du dossier p1 : media vide ; dossier
partiel : démarrage refusé. Les anciens /api/v1/assets restent le contrat P0.
Les URLs de contenu démo réutilisent GET/HEAD /api/v1/assets/{id}/content, Range206/416.
GET/HEAD /api/v1/demo/subtitles/{name} : fr-full.vtt/fr-forced.vtt/en-full.vtt,
text/vtt UTF8, autres noms404. Ressource préparée absente404. POST405, origine
tierce403. Ce contrat localhost sans authentification ne permet aucune bibliothèque
réelle. Voir [P1_WEB_INTEGRATION.md](https://github.com/maelmoreau21/Aether/blob/98dc878/docs/archive/milestones/P1_WEB_INTEGRATION.md) pour tests et limites.

## P1 — Catalogue de fixtures (15 octobre 2026)

Contrat ajouté, toujours sans authentification et limité à localhost :

| Méthode et route | Contrat |
| --- | --- |
| GET `/api/v1/catalog` | `{items,total,offset,limit,mode,notice}` ; œuvres `film` et `series` uniquement dans la liste |
| GET `/api/v1/catalog/{id}` | Fiche Work, `editions` et `seasons` ; épisode accessible par son ID explicite |

Liste : `kind=film|series` facultatif ; `q` facultatif (200 octets maximum),
recherche de sous-chaîne insensible à la casse après trim ;
`sort=title-asc|title-desc` (défaut ascendant), `offset` entier positif ou nul
(défaut 0), `limit=1..100` (défaut 24). Paramètre inconnu, valeur invalide ou
requête non décodable : 400 JSON `error=invalid_catalog_query`.
Liste sans fixture préparée : 200, `items=[]`, `total=0` et notice explicite.
Fiche inconnue ou fixtures absentes : 404 JSON `error=unknown_work`.
POST refusé par le routage (405) ; les protections Host/Origin/cross-site restent
applicables (403). Aucun chemin physique dans ce contrat.

Work : `id,kind,title,year,description,libraryId,synthetic`, avec compteurs
`seasonCount,episodeCount` lorsqu'applicables. `year=null` sur les fixtures.
Une fiche de série expose `seasons:[{id,number,title,episodes}]` ; chaque épisode
porte sa propre identité Work, son numéro et ses éditions. Une édition contient
`id,label,versions` ; une version `id,label,sources` ; une source
`id,assetIds,playbackMediaId`. `playbackMediaId` référence le descripteur existant
de `/api/v1/demo/media`, qui fournit URLs et Tracks. Aucun endpoint de session
autorisée, scan ou création de bibliothèque n'est ajouté.

`fixture-film` associe explicitement MKV et MP4 ; `fixture-series` regroupe une
saison et `fixture-episode-1` réutilisant la même mire. Ces IDs sont fixes,
pas issus d'une base, d'une fusion de titres ou d'un fournisseur de métadonnées.
Voir [CATALOGUE_P1.md](https://github.com/maelmoreau21/Aether/blob/98dc878/docs/archive/milestones/CATALOGUE_P1.md) pour les parcours, tests et prérequis de sécurité.

Validation locale : suite Rust 15 tests réussis ; parcours du catalogue sous
Chrome 155.0.8059.40 Windows headless, états vides injectés, 503/réessai, fiche
404 et pagination simulée 72 œuvres bornée à 24 cartes vérifiés.
Preuves `evidence/2026-10-15/catalogue/`. Ces essais ne valident pas un scanner,
une persistance SQLite ou les droits d'accès d'un futur catalogue personnel.

## P1 — persistance et bootstrap local

SQLite/SQLx et création du premier administrateur par CLI locale sont décrits
dans [LOCAL_ADMIN.md](LOCAL_ADMIN.md). La connexion et les sessions sécurisées
sont décrites dans [LOCAL_SESSIONS.md](LOCAL_SESSIONS.md). Fixtures uniquement
sur loopback ; aucune bibliothèque personnelle ajoutée.

## Administration bibliothèques P1 (fixtures)

- GET `/api/v1/admin/libraries` : `{libraries:[{id,name,kind,nodeId,root,enabled,userIds}]}`.
- POST même route : 201 et bibliothèque. PUT `/api/v1/admin/libraries/{id}` : 200.
  JSON `{name,kind:"films"|"series",nodeId:"local",root,enabled,userIds:[]}`.
  Nom 1..100 caractères, au plus 1000 comptes user actifs ; doublons normalisés.
  PUT remplace configuration et droits atomiquement ; aucun scan.
- GET `/api/v1/admin/users` : `{users:[{id,login,role}]}` actifs.
- GET `/api/v1/admin/roots` : `{roots:[racineCanonique]}` privée administrateur.

Session administrator requise ; Origin exact et x-csrf-token pour mutations.
401 sans session, 403 rôle/CSRF, 400 configuration, 404 modification ID absent.
Erreurs de structure JSON suivant Axum. Les routes média/catalogue vérifient
session et bibliothèque active/autorisée avant GET/HEAD/Range.

## Scanner Films local P1

Extension NFO : les mêmes routes exposent `originalTitle`, `plot`, `outline`,
`premiered`, `genres`, `rating`, `mpaa`, `externalIds`, `metadataProvenance` et
`metadataWarnings`. Titre/année/description utilisent les métadonnées éditoriales.
Aucun chemin NFO public ni nouvelle route ; voir [LOCAL_FILM_NFO.md](LOCAL_FILM_NFO.md).

Contrat réalisé : [LOCAL_FILM_SCANNER.md](LOCAL_FILM_SCANNER.md#jobs-et-api).
POST/GET `/api/v1/admin/libraries/{id}/scan`, états persistants et compteurs ;
POST réservé administrator avec CSRF, doublon409. Catalogue existant sur
inventaire SQLite, mode local-library, mêmes paramètres de recherche/tri/pagination.
GET `/api/v1/media/{assetId}` fournit le descripteur natif directement ;
GET/HEAD/Range `/api/v1/assets/{assetId}/content` garde les droits bibliothèque.
Media contient aussi `synthetic` (true pour les démos, false pour l'inventaire).
Configuration publique mode standalone-local avec MEDIA_LIBRARY_ROOT ; mode
localhost-fixtures conservé pour le banc expérimental isolé.

### Fiche technique d'un fichier — 4 novembre 2026

`GET /api/v1/assets/{assetId}/details` alimente le panneau « Informations
média ». Mêmes contrôles que les autres routes `/api/v1/assets/{id}/…` :
session (`401`), bibliothèque autorisée et non révoquée, Node non révoqué,
restriction parentale (`403 permission_denied` / `parental_restriction`, aussi
pour un identifiant inconnu). `404 unknown_media` si la ligne disparaît entre le
contrôle et la lecture. `Cache-Control: private, no-store`. Aucun paramètre :
l'asset est résolu par son identifiant opaque dans l'inventaire.

Réponse : `assetId`, `workId`, `available`, `pathsVisible`, `node`
(`id`, `name`, `kind` local/remote, `status` effectif connected/disconnected,
`connectionMode`), `library` (`id`, `name`, `kind` ; bibliothèque logique parente
pour un dossier multi-emplacements), `file` (`size`, `mime`, `modifiedAt` en
secondes), `container` (`formatName`, `formatLongName`, `durationSeconds`,
`bitRate`, `startTime`), `tracks` (index, `codecType`, `codecName`,
`codecLongName`, profil, dimensions, `pixFmt`, couleurs, `frameRate`, `bitRate`,
canaux, `sampleRate`, `language`, `title`, `disposition` booléenne),
`externalAudio` (langue, taille, décalage, piste), `externalSubtitles`
(`origin` sidecar/downloaded, langue, libellé, forcés, SDH, format) et
`chapterCount`. Les champs du probe sont copiés par liste blanche :
`format.filename`, extradata, données annexes et étiquettes arbitraires ne sont
jamais renvoyés.

Chemins : **administrator uniquement** (`pathsVisible: true`). `file.name`,
`file.relativePath` (relatif à la racine de la bibliothèque), `file.libraryRoot`,
`file.absolutePath` (racine telle que connue par le Node + chemin relatif, avec
le séparateur du Node) ainsi que `node.version` et les chemins des pistes audio
externes. Un compte `user` reçoit le Node, la bibliothèque et la description
technique sans aucun nom de fichier ni chemin. Ces chemins sont informatifs :
aucune route n'accepte de chemin en entrée. Test :
`cargo test -p aether-core --test asset_details`.

## P2 — contrôle interne de chaque requête directe (17 octobre 2026)

POST `/internal/v1/core/playback/authorize` reçoit des `PlaybackTokenClaims`
JSON, signés par le Node avec les mêmes en-têtes de protocole que ses callbacks.
Node/key/time/nonce/digest sont vérifiés avant toute lecture de droits. Le Core
vérifie la ressource, sa bibliothèque et son Node, la session encore active,
le compte, le rôle actuel et les permissions. Le contrôle de session et sa
coalescence d'activité sont ceux de P1. 200 `{"authorized":true}` uniquement
si tout est valide, sinon refus ; les réponses de décision sont signées avec
le digest des octets JSON. Identité Node invalide : refus avant décision.
Aucun cache positif et aucun jeton brut de session dans le contrat.

Les réponses d'appairage, rotation et autres réponses de contrôle incluent
également le digest du corps dans le MAC. Une ancienne réponse sans ce digest
n'est pas acceptée. Les clients internes ne suivent pas les redirections.
Les capacités de lecture publique exigent HTTPS, sauf pour les origines loopback
des tests locaux. Les URL historiques non conformes retombent sur le relais.
Voir [le contrat détaillé et les commandes](https://github.com/maelmoreau21/Aether/blob/98dc878/docs/archive/ci/P2_DOCKER_VALIDATION.md).
# Extension pistes externes et progression — 18 octobre 2026

- `GET /api/v1/media/{asset}` ajoute `workId`, les `subtitles` externes
  (`id/language/label/forced/sdh/sourceFormat/url`) et des choix audio dans
  `sources` (`externalAudioUrl/audioOffsetSeconds`, métadonnées réelles de piste).
- `GET|HEAD /api/v1/assets/{asset}/subtitles/{index}` : WebVTT normalisé du
  dernier scan publié. `GET|HEAD .../audio/{track}` : Ogg/Opus inventorié,
  local ou relais distant. Session et permissions live avant chaque requête ;
  `200/206/416`, index absent `404`, absence de session `401`, refus `403`.
  Aucun chemin disque accepté en paramètre.
  La clé audio est opaque et dépend du fichier inventorié (chemin privé haché,
  taille, mtime), pas de l'ordre des pistes : une ancienne URL échoue si la
  piste change, au lieu de sélectionner une autre piste après rescan.
- `GET /api/v1/progress` : historique du compte courant, 100 œuvres maximum,
  filtré par permissions live, avec titre, genre d'œuvre et série parente.
- `GET /api/v1/progress/{work}` : position, durée, `watched`, `revision` ;
  révision zéro si pas encore de séance. Durée connue fournie pour marquage manuel.
- `PUT /api/v1/progress/{work}` : JSON
  `{position,duration,watched,expectedRevision}` ; session et CSRF requis.
  Position/durée finies, `0 <= position <= duration <= 604800`, durée positive.
  Succès `200` avec nouvel état/révision ; conflit `409`, entrée invalide `422`,
  ressource interdite `403`. L'utilisateur est issu de la session, jamais du JSON.

Contrat et limites : [P3/P4](https://github.com/maelmoreau21/Aether/blob/98dc878/docs/archive/milestones/P3_P4_FEATURES.md).


## Flux progressifs — 24 octobre 2026

Les sources AV1 exposent `durationSeconds` et `videoStreamUrl`. `videoMime`
(RFC 6381 réel) n'est ajouté que si la configuration `av1C` est vérifiée.
Un client sans codec MSE vérifié échoue explicitement si la vidéo originale
ne se décode pas ; il ne déclenche pas de remux intégral automatique.
Le suffixe entier de
`video-stream-{index}-{millisecondes}` identifie la piste AV1 inventoriée et la position demandée, inférieure à 24 h
et à la durée inventoriée. GET copie les paquets vidéo vers un unique fMP4
progressif ; aucun fichier vidéo temporaire ni réencodage. Une requête annulée
tue son processus FFmpeg. HEAD vérifie la source sans lancer FFmpeg. Ce flux
ne propose pas de Range (416) ; le seek ferme le flux et en ouvre un autre à
la position voulue. Les assets originaux conservent HEAD/Range/206/416.
Quatre flux au maximum par service Node ; attente d'admission bornée à 250 ms.
La sortie est soumise au contrôle de débit du consommateur par blocs de 64 Kio.
Le lecteur borne les données vidéo encodées à 128 Mio et évince seulement
avant des keyframes connues. Un GOP empêchant cette éviction produit une erreur
explicite au plafond ; la mémoire interne du décodeur/navigateur reste distincte.

Pour les MP4 Opus dont les tables et références locales ont été validées au
scan, `audioSegmentUrl` utilise `opus-{trackId}-chunk-{n}` et
`audioSegmentMode: "absolute"`. `trackId` est l'identifiant MP4 vérifié, pas
l'ordinal ffprobe. Ce chemin Rust conserve les paquets, la configuration Opus
et les timestamps ; HEAD/Range/206/416 portent sur la représentation fMP4
virtuelle. Aucun processus FFmpeg ni fichier audio temporaire n'est requis.
Le parseur accepte un sous-ensemble strict, avec moov limité à 16 Mio, cache
d'index à 32 Mio/8 entrées, fenêtre à 8192 paquets/8 Mio et I/O de 64 Kio.
Un scan antérieur sans cette validation conserve le chemin FFmpeg jusqu'au
nouveau scan. Les autres MP4 et MKV gardent les fenêtres audio existantes.

Ces composants suivent les mêmes sessions, permissions, inventaires confinés
et relais signés Core/Node que les préparations. Ils n'acceptent aucun chemin
fourni par le navigateur. Un format hors sous-ensemble ou une saturation
produit une erreur explicite, jamais un transcodage audio implicite.
Le relais attend leurs en-têtes au maximum 35 s, indépendamment du budget
des anciennes préparations complètes. Les réponses d'erreur signées fixent
leur longueur avant calcul du digest, y compris pour le canal sortant.

## Préparation locale des pistes — 18 octobre 2026

`GET|HEAD /api/v1/assets/{id}/prepared/{component}` : session et droits bibliothèque
actuels obligatoires, y compris Range. `component` = `video` (AV1 vers fMP4 sans
audio), `audio-{index}` (Opus vers Ogg) ou `subtitle-{index}` (texte vers WebVTT).
Depuis le 22 octobre : `audio-{index}-chunk-{n}` copie une courte fenêtre Opus
en MP4 fragmenté (tranches de 10 s, une seconde de preroll, sortie bornée à 12 s).
Les indices et le début de fenêtre sont validés dans le probe inventorié avant
accès local ou relais distant. Maximum 8640 fenêtres ; pas de chemin client.
Un MP4 AV1 expose `prepareVideo: false`, `url` vers le contenu original avec
son index Range, `audioSegmentUrl` comme préfixe des fenêtres, et conserve
`externalAudioUrl` pour le repli Ogg si MSE Opus n'est pas disponible.

`packets-{index}-chunk-{n}` copie de la même façon une fenêtre AC-3, E-AC-3, DTS ou
TrueHD pour le décodeur du client (préfixe dans `clientAudio.url` du descripteur) : instants de
la source décalés de +10 s, 32 Mio au plus, aucun réglage d’encodage requis. Une fenêtre après la
fin de la piste ne contient aucun fragment. Voir
[STREAMING_COMPATIBILITY.md](STREAMING_COMPATIBILITY.md).

Indices validés dans le probe inventorié, jamais un chemin. 200/206/416 selon
Range, 401 anonyme, 403 sans droits, 422 piste absente/incompatible, 503 en cas
FFmpeg absent, préparation occupée/expirée ou saturation du cache. Les Nodes
distants utilisent le relais signé existant, y compris HEAD/Range et erreurs.
Une HEAD peut préparer le cache complet sur les anciens composants (borne
configurable, 900 s par défaut). Les nouvelles fenêtres passent directement
par GET borné, sans HEAD longue : travail FFmpeg plafonné à 20 s, huit attentes
au maximum de 5 s derrière le worker unique. Les fenêtres identiques rejoignent
une même préparation avant admission (64 demandes/64 clés au maximum,
attente bornée à 25 s ; annulation du leader autorise un successeur).
Le frontend ferme et annule ses
requêtes à la fermeture du lecteur. Le descripteur
expose `prepare: true` pour les sources concernées. Dépendance facultative,
bornes et limites : [préparation](PLAYER_TRACK_PREPARATION.md).

Depuis le correctif du 21 octobre 2026, une source originale avec plusieurs
pistes audio expose `language: "und"` : ce champ ne garantit pas la piste choisie
par le navigateur. Utiliser les sources `internal-N` pour une sélection précise.
Les échecs de préparation répondent HTTP 503 et un code JSON distinct :
`preparation_busy`, `preparation_cache_limit_reached`, `preparation_timeout`,
`preparation_tool_or_source_unavailable`, `unsupported_preparation`,
`preparation_configuration_invalid` ou `preparation_failed`. Le même code figure
dans l'en-tête informatif `x-media-preparation-error`, également pour HEAD sans
corps et après relais Core/Node. Il n'accorde aucun droit et ne remplace pas
l'autorisation de chaque accès média. Une piste non supportée reste HTTP 422
`unsupported_track` avant la préparation.

Catalogue : `sort=year-asc|year-desc|added-asc|added-desc` en plus des tris titre.
`sort=random` : échantillon aléatoire des œuvres éligibles (mêmes filtres de droits,
contrôle parental et facettes) ; `seed` (entier u64) facultatif rend l'ordre stable pour la
pagination, absent il est tiré à chaque requête. Avec `sort=random` seulement,
`minRating=0..10` ne garde que les œuvres dont la note effective (manuelle, sinon
fournisseur) atteint ce seuil. `unwatched=true` masque les œuvres vues par l'appelant.
Ces paramètres sont facultatifs : les requêtes existantes sont inchangées.
`addedAt` est un timestamp Unix ou NULL si la date historique est inconnue.

## Extension Général / Réseau / profil / actualisation (19 octobre 2026)

Voir [contrats et limites](SETTINGS_AND_REFRESH.md) pour les paramètres persistants du serveur,
la configuration réseau effective, les avatars de compte et les quatre modes de scan.
Les fournisseurs de métadonnées en ligne restent à développer.

Voir [Fiches, saisons, visuels et préférences privées](CATALOGUE_PRESENTATION.md) pour les extensions du 19 octobre 2026.

### Notes privées par demi-étoile et images conditionnelles (20 octobre 2026)

`PUT /api/v1/feedback/{workId}` accepte `rating: null` ou une valeur de 0,5 à 5 par pas de 0,5 ; une autre valeur renvoie 422. Le favori reste booléen, lié au compte authentifié, avec CSRF obligatoire. Les notes entières existantes sont conservées par la migration 0030 SQLite/PostgreSQL.

Les images locales `GET`/`HEAD /api/v1/assets/{id}/image` portent `private, no-cache`. `If-None-Match` correspondant à l'ETag renvoie 304 sans corps après les vérifications de session, droits et fichier. Les requêtes Range conservent leur traitement existant. Le relais distant n'assure pas encore la transmission complète des conditions de cache.

Depuis le 21 octobre, le paramètre facultatif `width=320|640|1280` demande une représentation réduite (hauteur maximale deux fois la largeur, sans agrandissement). Largeur inconnue ou paramètre répété : 400 `invalid_image_width`. Sans `width`, le contrat original est conservé. MIME JPEG ou PNG selon transparence, ou format original si une petite source est déjà plus légère ; GET/HEAD/Range/304 et contrôles des droits s'appliquent aussi aux représentations. Bornes et cache : [LOCAL_FILM_POSTERS.md](LOCAL_FILM_POSTERS.md).

## Extensions locales — 20 octobre 2026

Le premier contrat HTTP opérationnel est décrit dans [EXTENSIONS_API.md](EXTENSIONS_API.md)
et [extensions-v1.openapi.json](extensions-v1.openapi.json) : administration des éditeurs,
installation de paquets signés, consentements par bibliothèque, exécution Wasm bornée,
propositions de métadonnées et historique. Le catalogue distant a été ajouté le
21 octobre : [EXTENSION_REPOSITORIES.md](EXTENSION_REPOSITORIES.md). Trickplay et
Intro Skipper restent absents. Preuves et limites du contrat local initial :
`docs/evidence/2026-10-20/extensions/README.md`.

La rotation native des affiches utilise `artworkRotation` dans les préférences
du compte (`GET/PUT /api/v1/preferences`) ; la modification exige la session et
le CSRF. Les bornes et le comportement sont décrits dans
[ARTWORK_ROTATION.md](ARTWORK_ROTATION.md).
# Fonctions produit du 20 octobre 2026

Contrats comptes/sessions, musique, restrictions parentales, filtres, métadonnées,
listes, copies multi-Node, chapitres et téléchargements :
[PRODUCT_FEATURES.md](PRODUCT_FEATURES.md). Ces ajouts préservent les routes et
les contrôles de session existants.


Playlists et musique : [contrats, autorisations et limites](PLAYLISTS_AND_MUSIC.md#contrat-http).


### Catalogue progressif (23 octobre 2026)

`GET /api/v1/catalog?count=false` conserve les filtres et permissions habituels,
mais omet le comptage exact : `total=null`, `hasMore=true|false`. Le Core lit au
maximum `limit+1` résultats et décore seulement les `limit` cartes retournées.
L'interface utilise ce mode pour l'accueil, les grilles et la recherche ;
l'API garde le comptage exact par défaut (`count=true`). Le coût d'une page
profonde avec `offset` et les filtres complexes peut encore croître avec la
bibliothèque. Aucun délai navigateur de 50 ms n'est garanti par ce contrat.

Les sources AV1/Opus internes MKV proposent la vidéo originale avec l'audio
Opus segmenté. Depuis le 24 octobre, `videoStreamUrl` fournit le repli progressif
décrit ci-dessus lorsque la configuration AV1 est connue. Les anciens
descripteurs sans ce champ conservent `preparedVideoUrl`, une copie complète
validée avant publication. Les fenêtres audio évitent une copie audio complète
sur le parcours MKV quand MSE Opus est disponible.


### Portraits de la distribution (4 novembre 2026)

Chaque élément de `actors` du catalogue dont le fournisseur a donné un portrait
`https://` (`thumbUrl`, ou `thumb` d'un NFO) reçoit `imageUrl` :
`/api/v1/works/{work}/people/{key}/image`, où `key` vaut les 32 premiers
caractères hexadécimaux du SHA-256 de l'URL du fournisseur. `GET` exige une
session autorisée à lire l'œuvre (mêmes règles que les images de l'œuvre) et une
clé correspondant à un crédit de cette œuvre ; sinon `401`, `403` ou `404`
`unknown_person_image`. Au premier appel, le Core télécharge le portrait
seulement via un hôte HTTPS déclaré (`httpHosts`) par une extension activée,
autorisée pour la bibliothèque et disposant de `metadata.read` ou `images`
(mêmes contrôles DNS/IP, sans redirection, 10 Mio et 12 s au plus que les aperçus).
L'image décodée est réencodée en JPEG d'au plus 400×600 et conservée dans le
magasin d'assets (`person_images`). Réponses : `200 image/jpeg` avec `ETag`,
`Cache-Control: private, max-age=31536000, immutable`, `304` si l'`ETag`
correspond ; `404 person_image_host_denied` si aucun fournisseur autorisé ne
déclare l'hôte (non mémorisé) ; `404 person_image_unavailable` après un échec de
téléchargement ou de décodage, mémorisé six heures ; `503 person_image_busy` ou
`person_image_timeout` (quatre téléchargements simultanés au plus). L'URL du
fournisseur n'est jamais transmise au navigateur par cette route ; `thumbUrl`
reste présent dans le catalogue pour compatibilité mais l'interface ne le charge
pas (la CSP `img-src 'self'` le bloquerait).

## Détail de série paginé — 23 octobre 2026

`GET /api/v1/catalog/{id}?episodeLimit=24&episodeOffset=0&season=1`
active une réponse progressive. `episodeLimit` vaut de 1 à 100 ; `episodeOffset`
est borné à 1 000 000. Sans `season`, la première saison autorisée est choisie.
La réponse conserve les descripteurs `seasons` avec `episodeCount` mais seuls
les épisodes de la page sont hydratés dans `seasons[].episodes`. Les épisodes
comportent `seasonNumber`. La clé `episodesPage` contient
`{season,offset,limit,nextOffset,hasMore}` ; `season` peut être null lorsqu'aucun
épisode suivant n'existe.

Pour l'enchaînement, `?episodeAfter={episodeId}&episodeLimit=1` retourne le prochain
épisode autorisé dans l'ordre saison, numéro d'épisode, identifiant. Une ancre
inconnue retourne une page vide. Les permissions de bibliothèque, le contrôle
parental et la présence d'une source disponible s'appliquent **avant** la pagination.
Les comptes et offsets concernent donc les épisodes admissibles, sans sauter des
éléments autorisés après un épisode interdit. Le compte exact par saison nécessite
encore une requête agrégée ; seule l'hydratation des détails est bornée à la page.
Sans `episodeLimit`, le contrat historique complet est conservé.

## Réglages avancés de bibliothèque — 25 octobre 2026

Les routes administrateur `GET /api/v1/admin/libraries`,
`POST /api/v1/admin/libraries` et `PUT /api/v1/admin/libraries/{id}` utilisent
l'objet `options` décrit dans [LIBRARY_OPTIONS.md](LIBRARY_OPTIONS.md).
Session administrateur requise ; Origin et CSRF pour POST/PUT. Les préférences
avancées utilisent le même stockage JSON SQLite/PostgreSQL, sans nouvelle table.

| Champs `options` | Valeur par défaut / limites |
| --- | --- |
| `preferEmbeddedTitles` | `false` |
| `embeddedSubtitlePolicy` | `allow_all` ; choix `allow_all`, `allow_text`, `block_all` |
| `metadataProviders`, `imageProviders`, `similarItemsProviders`, `segmentProviders`, `subtitleProviders` | `[]` ; listes ordonnées de `{id, enabled}`, maximum 32 entrées chacune |
| `onlineRefreshIntervalDays` | `0` ; valeurs 0, 30, 60, 90 |
| `realtimeMonitoring`, `automaticCollections`, `introDetectionEnabled` | `false` |
| `saveNfoToMedia`, `saveImagesToMedia`, `saveSubtitlesToMedia` | `false` |
| `trickplayEnabled`, `trickplayDuringScan`, `trickplaySaveToMedia` | `false` |
| `trickplayIntervalSeconds` | `10` ; entier de 1 à 60 |
| `trickplayWidth` | `320` ; entier de 160 à 1920 |
| `chapterImagesEnabled`, `chapterImagesDuringScan`, `chapterImagesSaveToMedia` | `false` |
| `subtitleLanguages` | `["fr"]` ; maximum 16 codes de langue distincts |
| `subtitleOnlyMissing`, `subtitleRequireHash` | `true` |
| `subtitleDownloadEnabled`, `subtitleMatchAudio` | `false` |

Les identifiants de fournisseurs sont uniques dans chaque liste, de 1 à 100
caractères ASCII alphanumériques ou `._-`. Leur position est conservée comme
priorité ; un identifiant enregistré ne prouve pas que l'extension est installée
ou exécutable. Les codes de langue suivent la même validation structurelle que
`preferredMetadataLanguage` : 2 à 35 caractères, premier sous-tag alphabétique
de 2 à 8 caractères, sous-tags alphanumériques de 1 à 8 caractères séparés par `-`.

Champs inconnus et valeurs invalides sont rejetés ; les valeurs manquantes dans
un objet `options` reçoivent leurs valeurs par défaut. Un PUT omettant entièrement
`options` conserve l'objet existant. Les paramètres réservés sont sauvegardés
mais ne lancent aucun moteur de surveillance, collection, enrichissement Internet,
extraction trickplay/chapitres ou téléchargement de sous-titres. Les préférences
de sauvegarde dans les médias ne constituent pas une autorisation d'écriture :
les médias restent en lecture seule.

`preferEmbeddedTitles` agit au scan sur le titre du fichier, en repli lorsque
le NFO activé ne fournit pas de titre ; il ne change pas l'identité du média.
Le tag `title` du conteneur est limité à 512 caractères sans caractères de contrôle.

`embeddedSubtitlePolicy` filtre les sous-titres intégrés proposés par le lecteur
et contrôle leur préparation Core. `allow_text` reconnaît `subrip`, `webvtt`,
`ass`, `ssa`, `mov_text` ; `block_all` refuse une préparation intégrée avec
`422 embedded_subtitle_disabled`, avant le traitement local ou le relais distant.
Les pistes externes sont conservées. Le fichier original Direct Play contient
toujours ses pistes internes : cette préférence n'en retire pas les octets.

### Sessions personnelles (25 octobre 2026)

`GET /api/v1/account/sessions` retourne `{sessions:[{id,device,createdAt,lastSeenAt,expiresAt,current}]}` pour le compte courant uniquement. `DELETE /api/v1/account/sessions/{id}` révoque une session du compte (`404` si absente ou appartenant à un autre compte) ; `DELETE /api/v1/account/sessions` les révoque toutes. Mutations : Origin/CSRF requis (`403`), session valide requise (`401`), succès `204`. Dates Unix en secondes, identifiants publics distincts des secrets. Connexion locale/SSO : cookie persistant 30 jours, inactivité maximale 7 jours. Les sessions antérieures conservent leur expiration absolue. Voir [sessions](LOCAL_SESSIONS.md).


### Paroles musicales

`GET /api/v1/music/tracks/{id}/lyrics` exige une session et les droits sur la
bibliothèque. `text` contient les paroles locales ou celles déjà enregistrées
par une extension ; `source` vaut `library`, `extension` ou `unavailable`.
Pour une valeur d'extension encore identique à sa provenance, `provenance`
contient `extensionId` et `providerId` ; sinon il vaut `null`. Les paroles locales
priment sur une provenance périmée. Cette route ne lance pas de recherche réseau.
> Galerie d'avatars : `GET /api/v1/admin/avatars/migrate-legacy` compte les
> collections historiques et leurs images ; `POST` à la même adresse les
> transfère atomiquement, avec session administrateur et CSRF. Réponse
> `{packs,images}` ; conflit d'identifiants : 409, sans transfert. La
> désinstallation de l'ancienne extension est bloquée tant qu'elle possède des
> collections. Voir [collections d'avatars](PLUGIN_SETTINGS_AND_COLLECTIONS.md).
> Collecte d’images : les options de bibliothèque `artworkDeduplicate`,
> `artworkSimilarity`, `artworkMinPosterWidth` et `artworkMinPosterHeight`
> définissent la détection et les dimensions minimales. Valeurs, portée,
> héritage et limites : [Images et rotation](ARTWORK_ROTATION.md).

L'envoi multipart `POST /api/v1/admin/avatar-packs/upload` accepte soit `name`
pour créer une collection, soit `packId` pour ajouter à une collection native
existante, avec les champs `images`. Les deux champs sont exclusifs ; une
collection est limitée à 500 images. Session administrateur et CSRF requis.

Les avatars de compte sont obligatoires par défaut. `GET`/`PUT
/api/v1/admin/avatar-policy` (administrateur, CSRF pour PUT) lit/enregistre
`{allowCustom:true,allowGravatar:false,assignOnCreate:true,requireAvatar:true}`.
Les réglages existants d’import et d’attribution sont conservés ; `requireAvatar`
vaut true si absent. Le réglage Gravatar est retiré (true est refusé en 422).
`GET /api/v1/account/avatar/policy` retourne `{uploadAllowed,removeAllowed}` :
import selon `allowCustom`, suppression uniquement si `requireAvatar:false`.
`PUT /api/v1/account/avatar` normalise PNG/JPEG/WebP (2 Mio maximum) ; DELETE
supprime la référence. Session et CSRF requis, 403 si l’action est interdite.
`GET`/`HEAD` servent l’image ; sans image, 404 si facultative ou SVG local si
obligatoire. Les comptes obligatoires sans image sont complétés au démarrage.
L’attribution à la création s’applique si `assignOnCreate` ou `requireAvatar`.
Le bouton administrateur d’attribution des manquants reste une action explicite,
même lorsque les avatars sont facultatifs. Les anciens choix sont conservés.
L’application directe d’un avatar généré par extension (`apply:true`) reste
refusée en 403 (`avatar_gallery_required`).

Lorsque toutes les galeries sont vides, les routes de collections exposent
`native-orbits-fallback`, une galerie virtuelle locale, sans recréer les packs
supprimés. Retirer un pack ou une image conserve les copies déjà attribuées.

## Statistiques de lecture facultatives

Le contrat natif `/api/v1/playback/sessions`, les vues administrateur et
personnelles `/api/v1/{admin,account}/statistics`, la conservation et les règles
de calcul sont documentés dans [Statistiques](STATISTICS.md). La collecte est
désactivée par défaut ; elle n'altère pas les API de progression ou de feedback.
# Applications facultatives : demandes et signalements

Les routes `/api/v1/requests`, `/api/v1/reports`,
et `/api/v1/admin/acquisition/*` sont conditionnées aux
extensions officielles activées, avec session, CSRF pour les mutations et droits
vivants. [Contrat détaillé](REQUESTS_AND_REPORTS.md#connexions-et-api).

## Recherche tolérante et sagas (23 décembre 2026)

`GET /api/v1/catalog?q=…` : quand aucun film ni aucune série accessible ne contient le
texte saisi, la première page propose les titres les plus proches (faute de frappe, accent,
mot oublié, ordre des mots) et porte `"approximate": true`. Au plus 24 œuvres, la plus proche
d'abord (`sort` est ignoré), `hasMore: false`. Les droits, le contrôle parental et les autres
filtres s'appliquent comme d'habitude. Une recherche qui trouve quelque chose ne change pas ;
le champ est alors absent. La recherche musicale n'est pas concernée.

`GET /api/v1/catalog?collection={id}` : les films d'une saga, par l'identifiant présent dans
`collection.id` d'une œuvre (100 caractères au plus). Une correction manuelle de la saga
l'emporte sur le fournisseur. Page web : `/app/collection/?id={id}`.

## Corrections manuelles et découvertes ultérieures (23 décembre 2026)

`PUT /api/v1/admin/works/{work}/metadata` ne garde que ce qui a été décidé. Un champ envoyé vide
alors qu'aucune valeur n'était connue n'est pas enregistré : ce qu'un scan ou un fournisseur trouve
plus tard s'affiche. Un champ vidé alors qu'une valeur existait, ou verrouillé (`lockedFields`),
reste vide. L'enregistrement ne modifie plus le verrou des images.

Les corrections enregistrées auparavant contenaient tous les champs vides, sans dire lesquels
étaient voulus. Au démarrage, le Core retire ces champs vides (sauf ceux qui sont verrouillés) :
un champ vidé exprès avant cette version peut donc réapparaître, et il suffit de le vider de nouveau.

## Relier un journal personnel (24 décembre 2026)

Un autre logiciel du membre (Tavunote) garde ses vus, ses notes et ses favoris d'accord avec Aether.

**Obtenir l'accès.** Même parcours que la connexion d'un appareil : `POST /api/v1/auth/device/start`, puis
`POST .../poll` avec `{secret,tokenType:"sync"}`. Une fois le code approuvé par le membre, la réponse est
`{status:"authenticated",tokenType:"sync",user,accessToken}`. `accessToken` n'est pas une session mais une clé
`media_…` de portée `sync:self`, sans date de fin, à envoyer en `Authorization: Bearer`. Elle n'ouvre que les routes
ci-dessous ; toutes les autres répondent `401` ou `403`. Vingt liens au plus par compte (`409 too_many_links`).

**Y mettre fin.** Le lien figure dans `GET /api/v1/account/sessions` (`link:true`, `expiresAt:null`) et se retire comme
un appareil. « Déconnecter partout », un changement ou une réinitialisation du mot de passe y mettent fin aussi.

| Route | Réponse |
|---|---|
| `GET /api/v1/sync` | public : `{product:"Aether",sync:1,name}`, pour reconnaître le serveur ; avec la clé, aussi `direction` |
| `GET /api/v1/sync/library?after=&limit=` | `{items,next}` : films, séries et épisodes que le membre peut voir (droits, contrôle parental et horaires vérifiés à chaque appel), 500 au plus ; `next` se redonne dans `after` |
| `PUT /api/v1/sync/works/{id}` | ne change que les champs présents, rend `{watched,watchedAt,favorite,rating}` |
| `DELETE /api/v1/sync` | `204`, la clé ne vaut plus rien |

Un élément : `{id,kind,title,year,ids,series,season,episode,watched,watchedAt,favorite,rating}`. `ids` porte les numéros
`tmdb`, `imdb`, `tvdb` connus. Les copies réunies par le catalogue ont le même `id` et le même état, et peuvent revenir
plusieurs fois.

Corps du `PUT` : `watched`, `watchedAt` (secondes ; maintenant par défaut), `favorite`, `rating` (demi-étoiles de 0,5 à 5,
`0` retire la note). `watched` ne s'applique qu'à un film ou un épisode. Marquer « vu » ce qui l'est déjà garde sa date.
`watchedAt` est la dernière lecture allée au bout ; `null` si l'œuvre, déjà vue, a été rouverte sans être finie.
`403` : œuvre inconnue ou interdite. `422` : valeur invalide.

**Le sens** se choisit dans Aether (Paramètres, Synchronisation) : `both`, `import` (le journal vers Aether) ou `export`
(Aether vers le journal). Le journal le lit et s'y tient ; Aether aussi. En `export`, un `PUT` ne change rien et rend
l'état inchangé. En `import`, `library` rend des états vides à un journal qui n'envoie pas l'en-tête
`x-sync-direction` : il ne connaît pas les sens et recopierait ces avis chez lui.

## Relier Jellyfin (30 décembre 2026)

Vus, reprises, notes et favoris suivent un compte Jellyfin (10.9 ou plus récent). Aether appelle Jellyfin, jamais
l'inverse. Fonctionnement et limites : [SYNCHRONISATION.md](SYNCHRONISATION.md).

| Route | Réponse |
|---|---|
| `GET /api/v1/account/sync` | `{canConfigure,server,link,journals}` ; `server.url` seulement pour un administrateur |
| `PUT /api/v1/admin/sync/jellyfin` | administrateur : `{url}`, vérifiée par un appel réel ; `DELETE` retire le serveur et tous ses liens |
| `POST /api/v1/account/sync/jellyfin/start` | `{direction}` → `{code,server,expiresIn}` ; `409 quick_connect_off` |
| `POST /api/v1/account/sync/jellyfin/poll` | `{status:"pending"|"linked"}` ; `410 code_expired` |
| `PUT /api/v1/account/sync/jellyfin` | `{direction}` ; `DELETE` délie et rend l'accès à Jellyfin |
| `POST /api/v1/account/sync/jellyfin/run` | `202`, un passage complet part tout de suite |
| `PUT /api/v1/account/sync/journals/{id}` | `{direction}` d'un journal relié |

`link` : `{account,direction,linkedAt,checkedAt,running,problem,matched,unmatched}`, `problem` valant `down` (nouvel essai
dans dix minutes) ou `denied` (à relier de nouveau).

