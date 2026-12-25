# Extensions API v1 — premier parcours local

Les capacités signées `requests` et `reports` raccordent les applications
facultatives Demandes et Signalements à des écrans natifs. Elles n'accordent
aucun accès réseau arbitraire au Wasm. Contrats et limites :
[Demandes et Signalements](REQUESTS_AND_REPORTS.md).

> Stockage privé du 25 octobre : [contrat KV/objets v1](EXTENSION_STORAGE.md).
> `storage.private` est une capacité signée reconnue ; imports hôtes versionnés,
> SQLite/PostgreSQL et conservation explicite remplacent les exclusions de
> stockage privé des descriptions historiques ci-dessous.

> Images multiples et collecte bornée du25octobre : [contrat actuel](ARTWORK_ROTATION.md).
> Fournisseurs optionnels conservés ; stockage/déduplication et rotation par session natifs.

> Mise à jour du 23 octobre : aucune approbation d’éditeur ou de dépôt n’est requise.
> Les signatures restent vérifiées avec la clé du catalogue. Configuration dédiée,
> Toutes les bibliothèques et import d’avatars : [contrat actuel](PLUGIN_SETTINGS_AND_COLLECTIONS.md).
> Les étapes de confiance explicite historiques ci-dessous sont remplacées par ce contrat.

Les dépôts HTTPS et l’installation depuis Catalogue sont désormais décrits dans
[Dépôts et catalogue](EXTENSION_REPOSITORIES.md). Ils réutilisent les signatures,
la confiance explicite et l’activation séparée du parcours local ci-dessous.

Contrat indépendant du protocole interne Node, implémenté par le Core existant.
Ce sous-ensemble permet une extension de propositions de métadonnées, installée
sans recompiler le serveur. Il ne livre pas les quinze sections de la plateforme.
Voir [EXTENSIONS_AUDIT.md](https://github.com/maelmoreau21/Aether/blob/98dc878/docs/archive/audits/EXTENSIONS_AUDIT.md) pour les écarts et `extensions-v1.openapi.json` pour le
contrat HTTP. SQLite reste le défaut; migrations PostgreSQL équivalentes.

## Paquet et identité

Le Core ne contient aucun fournisseur de métadonnées intégré. Les fournisseurs
officiels sont des extensions distinctes dans le dépôt `Aether-Plugins`, non
installées et non activées par défaut. Les identifiants externes présents dans
des NFO/noms de dossiers ne déclenchent aucun appel à un fournisseur.

Le paquet est un objet JSON borné à 400 000 octets, sans archive à extraire :
`manifest`, `publisherId`, `wasm` (Base64 standard), `sha256` (hex minuscule),
`signature` (Ed25519, Base64 standard). Le manifeste Rust est dans
`crates/extension-sdk/src/lib.rs`; les champs d’identité sont obligatoires et les champs
inconnus sont refusés. Les permissions reconnues sont `metadata.read`,
`metadata.write`, `avatars`, `images`, `providers`, `storage.private`,
`playback.markers` et `subtitles`. Le parcours `subtitles.search` /
`subtitles.download` est décrit dans [Sous-titres manuels](OPENSUBTITLES.md).
Un identifiant de permission
ne crée pas à lui seul une opération métier dans l’interface.
Les identifiants comportent 1–80 caractères ASCII minuscules, chiffres, `._-`.
Version : trois composantes numériques. `apiVersion` doit valoir 1.

Le manifeste signé peut déclarer `httpHosts`, liste de 0 à 16 noms DNS exacts en
minuscules (sans URL, port, wildcard ni IP). Liste absente/vide : aucun accès
réseau. Cette déclaration est affichée dans l'administration avant installation
et activation. Modifier les domaines invalide la signature. Le Core transmet
uniquement cette liste au broker ; aucun droit ou en-tête d'authentification
n'est déduit du nom de l'extension. L'extension construit ses requêtes, paramètres
et en-têtes à partir de sa configuration privée.

Le champ vide est omis de la sérialisation afin de conserver la signature des
anciens paquets sans réseau. Les anciens paquets réseau doivent être recréés,
signés et réinstallés avec leurs domaines déclarés, puis activés explicitement.
Aucune permission réseau n'est attribuée automatiquement aux paquets existants.

La signature couvre les octets UTF-8 de la sérialisation compacte serde JSON du
tuple `["media-extension-package-v1", manifest, publisherId, sha256]` avec les
champs du manifeste dans l'ordre du type Rust. Utiliser `Package::signing_bytes`
ou l'outil de paquetage; il ne s'agit pas d'une canonicalisation JSON universelle.
Le digest est recalculé sur les octets Wasm avant vérification de signature.
La clé publique du catalogue (ou publicKey à l’import) vérifie la signature sans
approbation manuelle. Son digest identifie la clé côté Core, indépendamment du
nom d’auteur. Aucune clé privée dans le serveur. Les anciennes routes de gestion
de clés sont conservées pour compatibilité des outils existants.

### Signature hybride post-quantique

Un paquet peut porter, en plus de `signature`, un champ `mlDsaSignature` :
signature ML-DSA-65 (FIPS 204, mode pur, sans contexte) des mêmes octets. Une clé
d'éditeur est soit la clé Ed25519 (32 octets), soit la clé Ed25519 suivie de la
clé ML-DSA-65 (1 984 octets), en base64 dans `publicKey`. Avec une clé hybride les
deux signatures sont exigées ; avec une clé Ed25519 seule, seule la signature
classique est vérifiée (transition). Les paquets Ed25519 restent acceptés ; leur
refus sera annoncé dans une version ultérieure.

Une extension installée avec une clé Ed25519 passe à la clé hybride par une mise
à jour signée par les deux, dont la partie Ed25519 est celle déjà approuvée. Ses
données privées suivent. Ensuite, une mise à jour ou un retour à une version du
catalogue signée Ed25519 seul est refusé ; le rollback de la version précédente
reste possible et garde la clé hybride. La clé hybride est une entrée distincte :
révoquer la clé Ed25519 d'un éditeur ne la révoque pas. Un Core antérieur à ce format refuse un
paquet portant `mlDsaSignature`.

Le paquet est conservé en base applicative, hors médias; installation atomique
par insertion et unicité. Installation et activation restent séparées.
Une route de mise à jour en place existe désormais, mais son parcours complet
de compatibilité, consentement, sauvegarde et rollback n'est pas garanti.
Voir [Cycle de mise à jour](PLUGIN_UPDATE_LIFECYCLE.md) avant tout usage réel.
La désinstallation/réinstallation n'est pas un substitut de sauvegarde.
La conservation des résultats à la désinstallation est un choix explicite.

## ABI Rust/Wasm

Compiler pour `wasm32-unknown-unknown`. Aucun accès WASI, disque ou SQL.
Le seul import autorisé est `aether/aether_host_http`, pour le broker HTTPS
contrôlé par le Core (hôtes autorisés par fournisseur, refus des adresses privées).
Les hôtes proviennent du manifeste de l'extension, et non d'une table de fournisseurs
maintenue dans le serveur.
Exporter `memory`, `media_alloc(u32)->u32` et
`media_run(u32,u32)->u64`. Le SDK fournit la macro générique `extension!`.
Le host écrit l'entrée JSON dans l'allocation puis appelle `media_run`.
Le résultat encode le pointeur dans les 32 bits hauts et la longueur dans les
32 bits bas. Toutes les lectures et écritures mémoire sont vérifiées par l'hôte.

Enveloppe générique entrante : `{apiVersion,operation,input}`; enveloppe sortante :
`{apiVersion,result}`. Le runtime ne dépend pas du type métier. Chaque adaptateur
Core autorise son opération avant invocation et valide le résultat ensuite.
L’adaptateur historique `metadata.propose` reste compatible : entrée métier
`{apiVersion,workId,libraryId,title}` issue du catalogue persistant, résultat
`{title,summary}`. Le résultat est une proposition avec provenance de
l'extension/version/digest, jamais une écriture automatique dans l'œuvre.
Les chaînes sont affichées comme texte échappé, jamais HTML tiers.

Le parcours d’administration utilise désormais `metadata.search`, puis un choix
explicite de candidat et `metadata.details`. `POST .../{id}/run` accepte
`{workId,operation,input:{id}}` ; `id` est requis pour details/images. Le Core
fournit titre, année, type (`movie`, `tv_show`, `episode`) et identifiants externes
issus de l’œuvre, en tenant compte des corrections manuelles. Les données de
bibliothèque et la configuration ne peuvent pas être remplacées par le client.
`metadata.read` autorise search/details/propose ; `images` autorise
`metadata.images`. Les réponses sont validées selon leur opération et conservées
dans l’historique sous `{operation,output}` (la proposition simple conserve son
ancien format titre/résumé). Aucun premier résultat de recherche
n’est appliqué automatiquement.

`POST /api/v1/admin/extensions/identify/search` accepte
`{workId,title?,year?,provider?,externalIds?}`. Les identifiants déjà présents dans
le NFO/catalogue sont utilisés quand `externalIds` est absent. Un objet explicite
les remplace pour cette recherche seulement ; `{}` force une recherche par titre.
Les identifiants TMDb/TVDb doivent être numériques, IMDb doit commencer par `tt`
suivi de chiffres. Un identifiant du fournisseur sélectionné déclenche directement
`metadata.details`, sans imposer une correspondance avec le titre local, puis
retourne un candidat dans la liste habituelle. Les erreurs de fournisseur restent
visibles dans `errors` ; aucune écriture de métadonnées ne précède Appliquer.

L'automatisation utilise également les détails directs pour un identifiant connu
du fournisseur et vérifie l'identifiant retourné. Sans identifiant, elle recherche
le titre/année/type et accepte aussi le titre original du candidat.
Un candidat unique obtenu avec un identifiant d'un autre fournisseur (par exemple
IMDb vers TMDb) peut contourner la comparaison titre/année seulement si les détails
confirment exactement l'identifiant source ; une contradiction d'identifiant est
refusée. Le champ SDK
`synopsis` alimente `plot` avec les mêmes protections des corrections manuelles que
les autres champs. Les tests synthétiques ne prouvent pas l'accès à un compte
TMDb/IMDb réel.

Le bouton Appliquer fusionne les champs proposés avec les corrections existantes.
Les noms du SDK (`synopsis`, `originalTitle`, `externalIds`, `releaseDate`) sont
adaptés au catalogue ; les champs nuls et tableaux vides ne suppriment pas les
données existantes. La provenance indique l’extension. Les URL d’images sont
exclues de cette fusion.

Les images proposées sont importées explicitement avec
`POST .../{id}/image {workId,url,kind}` (`images` + `metadata.write`). HTTPS/443,
hôte signé, DNS public vérifié et épinglé, aucun proxy implicite ni redirection,
2 Mio maximum et délai 12 secondes. Le pipeline d’artwork existant réencode
l’image et expose ses variantes par les routes protégées habituelles. Aucun
secret du fournisseur n’est envoyé au serveur d’images.

Les comptes authentifiés disposent de `GET /api/v1/account/avatar/extensions`
et `POST /api/v1/account/avatar/extensions/{id}` avec
`{operation:"avatars.list"|"avatars.generate",pack?,seed?,apply?}`. POST requiert
CSRF ; extension active, éditeur actif et permission signée `avatars` sont
revérifiés pendant l’exécution. Aucun accès aux bibliothèques, à la configuration
privée ou au réseau n’est transmis. `apply:true` enregistre uniquement l’avatar
du compte courant. Les SVG sont limités à 32 Kio, 512 éléments et un sous-ensemble
de formes inertes sans scripts, styles, liens, références ou ressources externes.
Ils sont servis comme images avec CSP restrictive ; aucun HTML tiers n’est injecté.

La configuration de l’installation est ajoutée dans `input.config`, uniquement
sur le canal privé du worker. Les fournisseurs la lisent avec
`ProviderConfig::from_extension_input`; les clés de formulaire `api_key` et
`user_key` sont normalisées vers `apiKey` et `userKey`. Les secrets ne sont
jamais incorporés au paquet signé. Le serveur stocke cette configuration dans
la base applicative, accessible à l’administrateur ; cela ne constitue pas un
coffre de secrets chiffrés autonome.

Les champs de configuration de fournisseur affichés proviennent du manifeste
signé ; l'interface ne choisit plus d'adresse selon l'identifiant du plugin.
Une adresse `base_url` vide est omise avant l'appel : le fournisseur peut
alors utiliser sa propre valeur par défaut. Les préférences de langue du
catalogue restent fournies par le contexte de bibliothèque.

## Exécution et révocation

Wasmi 2.0.0 dans un worker temporaire distinct du Core; aucun chargement natif
d'extension. Un sous-processus natif seul laisserait au code invité les droits
de l'utilisateur système, raison de son exclusion pour ce parcours sans I/O.
Le choix ne prouve pas encore l'adéquation de Wasm/WASI pour FFmpeg ou les
empreintes audio; ces opérations Node demandent leur propre contrat contrôlé.

Limites fixes du runtime : module 256 Kio (1 Mio pour un paquet `targetAbi` 1.1, `MAX_MODULE`), entrée 64 Kio (256 Kio en 1.1, `MAX_INPUT_JSON`), sortie 64 Kio,
une mémoire linéaire de 64 Mio, une table de 4096 éléments, 2 milliards d'unités
de fuel, plus 1 500 par octet de réponse HTTP reçu (`FUEL_PER_RESPONSE_BYTE`), et délai maximal de 65 secondes. L'admission commune limite le Core à
quatre opérations simultanées et une par extension. Les tâches automatiques
occupent au plus trois places, conservant une place pour les opérations
interactives. Les appels Web saturés répondent `409 extension_busy` sans file
d'attente en mémoire ; les tâches automatiques conservent leur reprise dans la
file durable. Chaque invocation utilise un processus jetable distinct, arrêté
au dépassement du délai ou à l'annulation. Cette borne protège les ressources ;
elle ne garantit pas l'absence de contention avec la lecture sur une machine saturée.
Le broker autorise au plus 10 requêtes HTTP de 6 secondes et 256 Kio par réponse,
avec lecture bornée, hôte signé, DNS public épinglé et redirections refusées.
Les départs HTTP d'une invocation sont espacés d'au moins une seconde dans son
processus worker. Une réponse `429` ou `503` interrompt ses prochains appels et
émet un signal hôte de reprise au Core, indépendamment du résultat du guest.
`Retry-After` accepte les secondes ou une date HTTP, avec repli de 30 secondes
et borne de 1 seconde à 24 heures. La file durable conserve l'échéance de reprise ;
aucune attente fournisseur prolongée n'occupe un worker Wasm.
Le délai Web de ces opérations est de 70 secondes. Les erreurs fournisseurs
conservent leur code borné dans `pluginError` ; les messages bruts potentiellement
porteurs de secrets sont exclus des réponses et de l’historique.
La pile de valeurs de l’interpréteur est bornée à 64 Kio et la profondeur
d’appels à 128. Ces deux limites sont distinctes : Wasmi mesure la première
en octets. L’ancienne valeur de 1 024 octets empêchait l’exécution du manifeste
Rust/serde de TMDb (`call stack exhausted`).
La compilation et l'interprétation du module se font dans le worker, jamais
sur le chemin des requêtes de streaming. Les imports et fonctions start sont
refusés. L'environnement du worker est vidé, stderr supprimé; il est arrêté
si la requête disparaît. Le worker doit être installé à côté du binaire Core.

Les 64 Mio concernent la mémoire linéaire invitée, pas le RSS total du processus.
Ce parcours n'impose pas encore un quota RSS/CPU système configurable; fuel,
bornes structurelles et délai sont des contrôles complémentaires, pas cette
garantie. Le worker n'est pas un bac à sable OS contre une faille de l'interpréteur.

Chaque exécution vérifie session administrateur, bibliothèque active, Node non
révoqué, éditeur actif, extension activée et bibliothèque explicitement accordée.
Le rôle administrateur ne contourne pas le consentement d'extension. Les mêmes
états et la session sont revérifiés toutes les 30 ms et avant retour du résultat.
Un identifiant de génération unique empêche de réutiliser un résultat après
désactivation/réactivation ou désinstallation/réinstallation.

L'application manuelle de métadonnées via `POST /api/v1/admin/extensions/{id}/apply`
requiert aussi une extension installée/activée, son éditeur approuvé, la bibliothèque
accordée et la permission signée `metadata.write`, en plus de l'administrateur et
du CSRF. Extension inconnue : 404 ; permission/activation absente : 403. Les images
exposées au catalogue restent celles du pipeline d'artwork protégé ; cette opération
ne télécharge pas un `posterUrl` distant et n'écrase pas l'affiche choisie.

L'exécution est manuelle, courte, liée à la requête; l'historique est persistant.
Les 1 000 exécutions les plus récentes sont conservées; l'API en expose 100 à
la fois. Le journal administratif est séparé des résultats et sa conservation
n'est pas affectée par la suppression des données de l'extension.
Ce n'est pas une seconde file de tâches ni un second planificateur. Les tâches
longues et leur reprise doivent étendre les mécanismes existants dans un jalon
suivant. Les déconnexions Node n'interviennent pas dans ce calcul sur métadonnées
Core; aucun accès aux fichiers distants n'est revendiqué.

## Utilisation de la plateforme

Aucune extension officielle ou de démonstration n'est livrée, installée ou
activée par défaut. Les modules sous `tests/fixtures/extension-sdk` et les paquets
créés dans les tests sont exclusivement des fixtures de validation du SDK,
des signatures, des permissions et du runtime.

Un administrateur apporte le paquet signé d'un auteur tiers. Dans Administration
→ Extensions : approuver l'éditeur après vérification indépendante de sa clé,
importer le paquet JSON, choisir les bibliothèques et activer. L'écran permet
ensuite d'appeler les opérations métier réellement raccordées au Core.

Pour un parcours Windows détaillé, voir [Installation locale](INSTALLATION_LOCALE.md)
et le guide du dépôt voisin `Aether-Plugins`. Son script `Build-LocalPackage.ps1`
compile le Wasm, convertit le manifeste fournisseur et crée le paquet signé.

Pour l'auteur d'un paquet, l'outil de signature est générique :

```powershell
cargo build -p aether-core --bin media-extension-pack --bin media-extension-worker -j 1
media-extension-pack keygen CHEMIN_PRIVE.pk8
media-extension-pack pack MANIFEST.json MODULE.wasm CHEMIN_PRIVE.pk8 IDENTIFIANT_EDITEUR PAQUET.json
# Hybride : une clé ML-DSA en plus, puis son chemin en dernier argument de pack.
media-extension-pack keygen-pq CHEMIN_PQ.pk8
media-extension-pack public-key CHEMIN_PRIVE.pk8 CHEMIN_PQ.pk8
```

Les chemins sont ceux de l'auteur, jamais des chemins NAS envoyés par le
navigateur. `keygen` affiche la clé publique et refuse d'écraser une clé existante.
Protéger la clé privée avec les permissions du compte opérateur; ne pas la
committer ni la transmettre au serveur. Le worker doit rester à côté du Core.
Contrats du SDK : `crates/extension-sdk/README.md`.

Les modes standalone et distributed hébergent cette même API sur Core. Cela
ne constitue pas encore une preuve de tâches exécutées sur un Node distant.

## Suite non livrée

Catalogue officiel distant publié, mises à jour/rollback,
hooks durables, traitements planifiés Node, I/O média contrôlées,
stockage privé généralisé, coffre de secrets, traductions FR/EN complètes,
Trickplay, Intro Skipper, récupération automatique et massive des affiches,
parcours dédiés aux images fanart.tv/avatars et statistiques. TMDb et IMDb ont
un premier parcours manuel de proposition ; leur fonctionnement sur un compte
fournisseur réel reste à vérifier avec ses clés et conditions. Leur absence
est signalée dans l'administration; le fonctionnement du serveur n'en dépend pas.

Interface actuelle : installation par Catalogue/Dépôts. L'import manuel signé passe par les fichiers du serveur, sans envoi dans l'interface : [procédure](PLAYLISTS_AND_MUSIC.md#extensions). Les descriptions historiques d'envoi JSON concernent le contrat API.


### Paroles (`lyrics.get`)

L'opération générique `lyrics.get` exige `metadata.read` et reçoit `track`,
`artist`, `album` et `durationSecs` entier ou nul, conformément à
`LyricsRequest` du SDK. Elle peut retourner `plain` et `synced` ; le Core
privilégie le texte synchronisé non vide et borne les paroles enregistrées à
32 Kio. La provenance est conservée et une modification locale ultérieure
reste prioritaire. Les recherches restent soumises aux politiques et tâches
d'automatisation ; la lecture des paroles ne déclenche pas elle-même de recherche.
Les tâches `lyrics.get` ne sont pas admises pour une piste ayant déjà des
paroles. Le cache de résultat d'automatisation est distinct des paroles de la
piste. Un scan conserve un texte externe si sa provenance et les propriétés de
la piste correspondent encore ; les paroles locales présentes restent
prioritaires. Aucun appel LRCLIB réel n'est prouvé par ce contrat.

### Photos des artistes (`artists.images`)

L'opération `artists.images` exige la permission du même nom, accordée pour toutes les
bibliothèques à l'installation. Elle reçoit `{apiVersion, libraryId, artists, config}`, huit noms au
plus, et retourne un tableau `[{artist, imageUrl}]` : `artist` reprend le nom demandé,
`imageUrl` est une adresse HTTPS sur un hôte déclaré dans `httpHosts`. Un artiste absent
de la réponse est considéré inconnu et redemandé plus tard ; une erreur fait retenter
l'ensemble. Le Core télécharge l'image par le même chemin protégé que les autres, la
conserve et la sert : le navigateur ne contacte jamais le fournisseur. Une photo choisie
par l'administrateur ou présente dans le dossier de l'artiste reste prioritaire.

### Musique en ligne (`music.online`)

La permission `music.online` couvre deux opérations, accordées pour toutes les bibliothèques à
l'installation :

- `music.online.search` reçoit `{apiVersion, query, config}` et retourne un tableau de 50 titres au plus ;
- `music.online.track` reçoit `{apiVersion, id, config}` et retourne un seul titre, celui de cet `id`.
  Le Core l'appelle quand il n'a plus le titre en mémoire (dix minutes, ou après un redémarrage).

Un titre est `{id, title, artist, album?, duration?, streamUrl, coverUrl?, pageUrl?}`. `id` : 128
caractères au plus parmi lettres, chiffres, `.`, `_` et `-`. Les adresses sont en HTTPS ; `streamUrl`
et `coverUrl` commencent sur un hôte déclaré dans `httpHosts`, qui peut rediriger (quatre fois au
plus) vers une autre adresse publique. Un seul titre mal formé fait refuser toute la réponse.

Le Core relaie le son (`audio/*` uniquement, plages comprises) et les pochettes (JPEG, PNG ou WebP,
5 Mo au plus) sans les conserver ni les convertir : le navigateur ne contacte jamais le service.
Seul `pageUrl`, le lien de crédit, y mène. N'utilisez que des services dont l'API officielle
autorise l'écoute complète dans une application tierce.

### Correspondance musicale automatique

Une recherche musicale automatique doit renvoyer un unique candidat avec un
identifiant non vide, le type musical, le titre et le nom d'artiste correspondant exactement
après normalisation des espaces et de la casse. Une durée fournie des deux côtés
est contrôlée. Les détails obtenus doivent conserver l'identifiant du candidat
et ne pas contredire son titre. Les anciens résultats enregistrés sous les règles
de correspondance précédentes ne sont pas réutilisés. Une réponse ambiguë ou
incomplète ne provoque aucune adoption automatique. Le champ optionnel structuré `artist` des résultats musicaux porte le crédit
artiste exact. Les sources MusicBrainz et Discogs ont été adaptées pour le fournir ;
les paquets précédemment publiés ne sont pas modifiés. Le Core recherche l'album
avec son artiste lorsque les deux sont connus, sans assimiler titre de piste et
titre de sortie. Les résultats incomplets ne sont pas associés automatiquement.

Le cache automatique des fournisseurs dépend aussi des réglages effectifs, de
la génération et de l'empreinte du paquet. Les réglages ne sont pas enregistrés
en clair dans sa clé : une signature HMAC avec une clé aléatoire en mémoire les
isole. Cette clé change au redémarrage, ce qui invalide alors le cache de ce
processus. Le scheduler examine au plus 64 entrées par minute, par clé primaire,
pour supprimer les entrées expirées sans balayage complet dans les requêtes HTTP.

La réponse `lyrics.get` doit respecter le type `Lyrics` du SDK ; le Core borne
les textes et vérifie le titre, l’artiste et la durée lorsqu’elle est disponible
avant application, y compris pour les réponses en cache. Un fournisseur qui ne
peut pas confirmer l’identité renvoie une erreur sans interrompre la lecture.
