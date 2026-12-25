> Jalon OIDC (18 octobre 2026) : Code + PKCE S256, découverte/JWKS, identités
> issuer/subject et sessions Core communes aux deux modes Docker.
> Contrat, configuration et limites : [OIDC](OIDC.md). Les exclusions OIDC
> dans les jalons historiques ci-dessous ne décrivent plus ce parcours.

> Mise à jour P1 bibliothèques : droits explicites SQLite et administration
> session/rôle/CSRF livrés sur fixtures. Les restrictions administrator seule
> ci-dessous sont historiques. Voir [LIBRARIES_AND_SCANNER.md](LIBRARIES_AND_SCANNER.md).

# Connexion et sessions locales — P1

Ce jalon réutilise le compte créé par `media-bootstrap` et SQLite. Aucun compte
par défaut, inscription publique, OIDC, multi-Node ou média personnel ajouté.
Le lecteur et les fichiers synthétiques restent les mêmes.

## Contrat HTTP

| Route | Comportement |
|---|---|
| `POST /api/v1/auth/login` | JSON `{login,password}`, Origin exact requis ; réponse `{user:{id,login,role},csrfToken}` et cookie |
| `GET /api/v1/auth/me` | Même identité/CSRF ; `401` sans session valide |
| `POST /api/v1/auth/logout` | Origin exact et `x-csrf-token` requis ; suppression SQLite, cookie expiré, `204` |

Mauvais secret, compte absent ou désactivé : même `401 invalid_credentials`.
Un compte absent déclenche aussi une vérification Argon2id factice. Taille JSON
limitée à 4096 octets, identifiant à 64 octets, secret à 512 octets.
Deux calculs Argon2 au maximum simultanément ; budget global persistant de
10 tentatives par fenêtre de 60 secondes, indépendamment du login. Le dépassement
renvoie `429`. Cette politique locale peut bloquer temporairement tout le monde
si un acteur épuise le budget ; elle ne constitue pas une défense réseau distribuée.

## Session et CSRF

À chaque connexion, nouveau jeton aléatoire composé de deux UUID v4 OS
(244 bits aléatoires). SQLite ne conserve que SHA-256 du jeton, user_id et dates.
Cookie `aether_session`, `Path=/`, `HttpOnly`, `SameSite=Strict`, durée maximale
30 jours ; `Secure` pour une origine HTTPS. HTTP est limité au loopback.
L'origine locale par défaut est `http://127.0.0.1:MEDIA_PORT` (3000 par défaut).
`MEDIA_PUBLIC_URL` permet de déclarer une origine exacte sans chemin, par exemple
`https://media.example.test` ; Host et Origin doivent correspondre à cette
configuration. Les en-têtes Forwarded/X-Forwarded-* ne sont pas utilisés pour
décider des cookies. Le Core ne termine pas TLS et reste lié au loopback :
HTTPS nécessite une terminaison TLS de confiance avec Host conservé, à valider
dans un futur jalon de déploiement. Aucun proxy n'a été installé ou publié ici.
Expiration absolue 30 jours (`2 592 000 s`) et expiration par inactivité après 7 jours (`604 800 s`)
sans requête authentifiée, contrôlées à chaque requête directement dans SQLite via un
`SELECT` joint (`sessions`, `users`, `local_credentials`) en mode WAL sans verrou d'écriture ;
aucun cache d'autorisation positif n'est utilisé, de sorte qu'une déconnexion, révocation,
modification de rôle ou désactivation de compte (`disabled_at IS NOT NULL`) est effective
immédiatement dès la requête suivante.

La mise à jour d'activité (`last_seen_at`) est découplée de la lecture d'authentification :
- Un worker unique par `AuthState` regroupe les rafraîchissements par lots (`TOUCH_BATCH_SIZE = 64`)
  depuis une file en mémoire bornée (`MAX_PENDING_TOUCHES = 4096`) avec cadence de coalescence
  par session (`TOUCH_INTERVAL_SECONDS = 60 s`) et micro-fenêtre de regroupement (`20 ms`).
- L'`UPDATE` SQLite est strictement conditionnel (`expires_at > unixepoch() AND last_seen_at > unixepoch() - 604800 AND disabled_at IS NULL`) :
  une session déjà expirée ou révoquée ne peut jamais être prolongée ni ressuscitée.
- Sous verrou d'écriture SQLite prolongé (ex. `BEGIN IMMEDIATE` maintenu 30 s lors d'une publication),
  le worker utilise un `busy_timeout` court (`15 ms`) et un backoff (`150 ms`) sans immobiliser
  les connexions de lecture du pool ; les lectures authentifiées (`/auth/me`, catalogue, descripteurs,
  streaming Range) répondent immédiatement sur le snapshot WAL.
- **Compromis explicite sur l'expiration glissante (choix fail-closed)** : en raison du seuil de
  coalescence de 60 s et de la persistance différée, un arrêt brutal avant flush ou un verrou
  d'écriture SQLite couvrant les toutes dernières secondes des 7 jours d'inactivité ne prolonge
  pas la session en mémoire au-delà du `last_seen_at` commité dans SQLite. Ce choix fail-closed
  peut avancer l'expiration inactive d'au plus 60 s (ou de la durée du verrou si la session était
  déjà à moins de 30 s de l'échéance), mais garantit qu'aucune session expirée ou révoquée n'est
  jamais acceptée ni réactivée.

Le jeton CSRF est dérivé du secret de session avec séparation de domaine ;
il est transmis par l'API, conservé uniquement en mémoire Web et doit être fourni
dans l'en-tête de déconnexion. Origin et Fetch-Site sont aussi contrôlés.
La connexion exige Origin afin d'empêcher le login CSRF. Aucune session ni
aucun jeton d'authentification n'est conservé dans localStorage.
Une déconnexion révoque la session courante, pas toutes les connexions du compte.

Côté frontend (`apps/web/src/lib/auth/session.ts` et `apps/web/src/lib/catalog/api.ts`),
le cache en mémoire des descripteurs médias (`descriptorCache`, borné à 128 entrées) est
strictement isolé par une génération de session monotone (`sessionGeneration`) :
- Toute connexion (`login`), déconnexion (`logout`), expiration (`HTTP 401`) ou modification
  du compte authentifié (`readSession`, `session.set`) incrémente la génération et purge
  immédiatement le cache des descripteurs.
- Les réponses tardives de requêtes ou préchargements initiés sous une génération antérieure
  (ou avant un `clearDescriptorCache()`) sont ignorées à leur retour et ne peuvent jamais
  repeupler le cache de la nouvelle session.
- Un `HTTP 401` issu d'une ancienne génération reçu après une reconnexion est ignoré et ne
  déconnecte pas la nouvelle session.
- Un `HTTP 403` invalide immédiatement les descripteurs en cache pour la génération courante.
- Le cache sert uniquement à accélérer l'affichage des libellés de versions et le préchargement
  au survol/focus ; chaque lancement de lecture (`revalidateMediaDescriptor`) revalide les
  droits auprès du serveur avant d'ouvrir le lecteur vidéo.

## Connexion par QR code — 5 novembre 2026

La page `/app/login/` propose « Afficher le QR code », y compris quand la connexion
locale est désactivée. Sur un téléphone déjà connecté, scanner ce QR ouvre
`/app/connect/` ; on peut aussi saisir le code dans Paramètres → Appareils et sessions.
L’utilisateur vérifie le navigateur demandeur et confirme « Autoriser la connexion ».
Le scan seul n’autorise rien. Les comptes SSO sans mot de passe local utilisent
leur session Core existante, sans créer d’identifiants locaux ni transférer de jeton OIDC.
Si le téléphone doit se reconnecter, seul le code public est conservé en sessionStorage
pour reprendre la confirmation après la connexion locale ou le retour SSO.

Chaque demande expire après cinq minutes. Le code public de huit caractères
hexadécimaux sert uniquement à autoriser ; le secret aléatoire de 64 caractères
reste en mémoire du navigateur demandeur et dans le corps des requêtes, jamais
dans le QR, une URL ou localStorage. La base ne contient que leurs SHA-256.
Le code public est dans le fragment du lien, absent des URLs HTTP et Referer.
Les quatre opérations exigent une origine autorisée (sauf le parcours natif décrit
ci-dessous) ; inspecter et approuver
exigent aussi une session vivante et un jeton CSRF. Création : dix demandes par
minute/client, plafond global de 256 ; inspection/approbation : dix essais par
minute/session, compteurs persistants. La consommation est transactionnelle et
à usage unique, avec revalidation de la session approbatrice, du compte actif et
des restrictions d’accès. Sa révocation annule les approbations non consommées.
Le nouvel appareil obtient sa propre session révocable et les expirations usuelles.

La nouvelle table idempotente est créée sur bases neuves et existantes SQLite et
PostgreSQL. Les tests ciblés couvrent SQLite et un compte SSO synthétique ; cela
ne prouve ni un échange avec un fournisseur OIDC réel ni un scan sur téléphone
physique. Le téléphone et le nouvel appareil doivent atteindre la même URL
publique configurée (une URL loopback n’est pas accessible depuis un téléphone).

## Applications natives : jeton d'appareil — 10 novembre 2026

Les applications mobiles, TV et bureau n'utilisent pas de cookie. Elles obtiennent
un jeton de session ordinaire (même table `sessions`, mêmes expirations, même
révocation dans Appareils et sessions) et l'envoient dans
`Authorization: Bearer <jeton>` sur toutes les routes qui acceptent le cookie,
y compris les URL de lecture signées et le WebSocket « Regarder ensemble ».

| Route | Comportement natif |
|---|---|
| `POST /api/v1/auth/device/start` | Accepté sans `Origin` ni `Sec-Fetch-Site` ; une origine étrangère reste refusée. Le nom affiché vient du `User-Agent` (ex. `Aether-Android/1.0 (Pixel 9)`) |
| `POST /api/v1/auth/device/poll` | Avec `"tokenType":"bearer"` : `{status:"authenticated",user,tokenType,accessToken,expiresIn}`, sans cookie ni `csrfToken`, `Cache-Control: no-store` |
| `POST /api/v1/auth/login` | Même option `"tokenType":"bearer"` et même réponse, pour la connexion par mot de passe |
| `POST /api/v1/auth/token/refresh` | Bearer uniquement : nouveau jeton de 30 jours, même appareil ; l'ancien reste valable 60 s puis expire et ne peut plus être renouvelé |
| `POST /api/v1/auth/device/inspect`, `approve` | Utilisables en Bearer : un téléphone connecté peut approuver une TV |

Règles de sécurité :
- Un en-tête `Authorization` n'est jamais ajouté par un navigateur de lui-même ;
  une requête Bearer est donc exemptée de CSRF et du contrôle d'origine.
- Si un cookie est présent, il l'emporte : la requête garde CSRF et origine, quel
  que soit l'en-tête `Authorization`. Un en-tête qui n'est pas un jeton de session
  (JWT d'un proxy, `Basic`, en-têtes répétés) est ignoré et ne casse pas le cookie.
- Le mode cookie de `poll` et de `login` garde l'origine exacte (pas de login CSRF).
- L'inactivité de 7 jours s'applique aussi aux appareils : l'application renouvelle
  son jeton à l'ouverture et en tâche de fond (WorkManager, `BGAppRefreshTask`)
  bien avant l'expiration absolue, et le range dans le trousseau du système.
- La déconnexion Bearer (`POST /api/v1/auth/logout`) ne renvoie aucun cookie.
- Pour la lecture native et la diffusion (Chromecast, AirPlay), l'application
  demande une URL HLS autorisée par asset : voir [HLS.md](HLS.md).

Vérifié par les tests unitaires `auth::` et par `tests/postgres.rs`, qui rejoue ce
parcours à travers `secure_app` sur SQLite et sur PostgreSQL 19 (`--include-ignored`).

## Plusieurs comptes sur un appareil partagé — 12 novembre 2026

Jusqu'à six comptes restent connectés sur un même navigateur ou une même télévision :
la session active est le cookie habituel, les autres sont « mises de côté » dans le
cookie `HttpOnly` `aether_accounts` (`GET /api/v1/auth/accounts`, `POST …/park`,
`…/switch`, `…/forget`).

- **Code de compte** : chaque compte peut définir un code de 4 à 6 chiffres
  (Paramètres → Sécurité, `PUT /api/v1/account/profiles/{sonId}/pin`, `{"pin": null}`
  pour le retirer). Il est stocké haché (Argon2id) dans `account_profiles`, ligne
  `user_id = owner_id`, sans changement de schéma.
- **Bascule** : `POST /api/v1/auth/accounts/switch` accepte `{"userId","pin"}`. Un
  compte protégé répond `403 pin_required` sans code et `403 invalid_pin` avec un
  mauvais code ; 5 essais par minute et par compte, tous appareils confondus
  (`429 try_later`). La liste expose `hasPin` pour chaque compte.
- **Au lancement** : lorsque plusieurs comptes sont connectés et qu'aucun n'a encore
  été choisi dans cette session de l'application (`sessionStorage`), le Web met le
  compte actif de côté et ouvre « Qui regarde ? » (`/accounts`), avec un pavé
  numérique utilisable à la télécommande. Revenir sur le compte précédent demande
  donc aussi son code.
- **Limite** : le choix au lancement est appliqué par l'interface ; c'est le Core qui
  exige le code lors de la bascule. Un compte sans code s'ouvre sans saisie.

## Profils d'un compte : mêmes règles, mêmes sessions — 22 décembre 2026

Un profil est un utilisateur sans identifiants, rattaché à un compte. Il n'est jamais un moyen
d'échapper à ce qui vise ce compte :

- **Règles** : âge maximal, étiquettes bloquées, horaires, types de médias interdits et refus de
  téléchargement fixés sur le compte (ou par ses groupes) s'appliquent aussi à tous ses profils, y
  compris ceux créés avant la règle. La règle propre au profil s'y ajoute ; la plus stricte l'emporte.
  La vue `effective_parental_policies` (`schema/derived.sql`) porte cet héritage.
- **Sessions** : changer ou réinitialiser le mot de passe, retirer la double authentification
  (administrateur), changer le rôle, désactiver le compte, perdre ses groupes SSO et « déconnecter
  tous les appareils » ferment les sessions du compte **et de ses profils**. Un profil d'un compte
  désactivé n'ouvre plus rien.
- **Double authentification** : 10 essais du second facteur par minute et par compte, toutes adresses
  et tous `mfaToken` confondus (`429 try_later`), remis à zéro par une connexion réussie.
- **WebSocket** (télécommande, « Regarder ensemble ») : ouverts par cookie, ils exigent l'origine du
  serveur, même si l'administrateur a autorisé toutes les origines (`*`). Les jetons d'appareil ne
  sont pas concernés.

## Permissions et isolation P0

Le constructeur `secure_app` du binaire impose une session puis le droit de
lecture **avant** les handlers catalogue, descripteurs, fichiers, sous-titres,
MSE/DASH et leurs dérivés. Même contrôle pour GET, HEAD et Range : `401` sans
session ; `403` pour un compte `user` sans droits. L'administrateur peut lire
l'unique inventaire synthétique actuel. Les deux rôles restent exclusivement
`administrator` et `user`.

Les droits par bibliothèque et par média ne sont pas encore stockés : aucun
utilisateur ordinaire n'a de permission implicite et aucune bibliothèque réelle
ne peut être connectée. L'administration Web est une mention réservée au rôle,
sans écran de gestion. Les futures ressources devront être liées explicitement
à une bibliothèque et vérifiées sur chaque chemin de lecture.

Le constructeur historique sans authentification n'est compilé qu'avec la
feature explicite `fixture-bench` pour les tests P0. Le binaire utilise toujours
`secure_app`, même compilé avec cette feature ; aucune variable d'environnement
ne désactive son authentification.

## Limites

Le service reste lié à 127.0.0.1. Pas de déploiement NAS/LAN/public validé, pas de
garantie contre un opérateur OS hostile. Les ACL du dossier SQLite et les limites
TOCTOU du banc restent applicables. Un flux HTTP déjà autorisé n'est pas interrompu
au milieu de son corps après logout/expiration : les prochaines requêtes sont
refusées. Une lecture continue sans nouvelle requête peut dépasser le délai idle.
Les sessions expirées sont nettoyées à la connexion suivante, sans tâche de fond.
Pas d'interface de révocation globale ou de récupération de compte dans ce jalon.

Référence de conception : [OWASP Session Management](https://cheatsheetseries.owasp.org/cheatsheets/Session_Management_Cheat_Sheet.html).
Les preuves locales et commandes exécutées sont consignées dans [MEMORY_2026-11-03.md](https://github.com/maelmoreau21/Aether/blob/98dc878/docs/archive/MEMORY_2026-11-03.md).

## Rejouer les vérifications

Depuis la racine, avec les fixtures synthétiques déjà préparées :

```powershell
cargo fmt --check
cargo clippy --locked --all-features --all-targets -- -D warnings
cargo test --locked --all-features
npm --prefix apps/web run check
npm --prefix apps/web run lint
npm --prefix apps/web test
npm --prefix apps/web run build
cargo test --locked --test browser_auth -- --ignored --nocapture
```

Le dernier test utilise Chrome/Playwright installés, une base temporaire et un
compte synthétique jetable. Ne pas lancer simultanément d'autres tests dans ce
même processus de test : il positionne le répertoire courant pour ServeDir.
`core_restart` démarre réellement trois processus du binaire : session conservée
après arrêt/reprise, puis révocation conservée après un second redémarrage.
Les fixtures et les bases réelles de l'opérateur ne sont pas modifiées.

## Appareils personnels

Paramètres > Appareils et sessions présente les connexions sous forme de cartes,
avec la session actuelle en premier, un nom lisible du navigateur et du système,
les dates de connexion, d’activité et d’expiration. Le User-Agent complet reste
consultable dans les détails ; il ne constitue pas une identification matérielle.
La liste propose une actualisation, une révocation individuelle et une déconnexion
générale avec confirmation, incluant la session courante. Les erreurs gardent la
liste connue visible et permettent de réessayer.

`GET /api/v1/account/sessions` liste uniquement les sessions du compte.
`DELETE` sur cette route ou `/api/v1/account/sessions/{id}` exige propriétaire et
CSRF. Une reconnexion est nécessaire pour obtenir la nouvelle expiration absolue.

## Journaux reliés — 24 décembre 2026

Le même code peut accorder à un autre logiciel, au lieu d'une session, une clé limitée aux vus, aux notes et aux favoris :
voir [l'API](API.md#relier-un-journal-personnel-24-décembre-2026). Ces liens apparaissent parmi les appareils du compte et
se retirent de la même façon.
