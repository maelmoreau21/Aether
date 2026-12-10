# Architecture — journal historique (octobre–novembre 2026)

> Archivé le 30 novembre 2026 depuis `ARCHITECTURE.md`. Jalons datés, conservés pour le contexte : ils
> ne décrivent pas l'état courant et ne sont pas des tâches. L'état réel est dans le code, les tests,
> [`../../ARCHITECTURE.md`](../../ARCHITECTURE.md) et [`../BACKEND_MODULES.md`](../BACKEND_MODULES.md).

## Bandeaux de jalons

> Moteur de tâches à Core unique (25 octobre 2026) : file SQLite/PostgreSQL persistante, décisions Core, exécution confinée dans les Media Nodes appairés et dans le Node standalone, leases/tentatives et priorité à la lecture. Les travaux distribués n’exigent pas plusieurs Core ni un broker externe. Contrat réel et limites : [DISTRIBUTED_TASKS.md](docs/DISTRIBUTED_TASKS.md).

> PostgreSQL 18 optionnel en cours de validation : moteur explicite, migrations indépendantes et premier contrat HTTP commun réussi sur SQLite et PostgreSQL. Voir [PostgreSQL](docs/POSTGRESQL.md) et .ai/MEMORY.md ; P2 reste ouvert.

> CI/GHCR (18 octobre 2026) : validation YAML réparée localement, publication
> réutilisable conditionnée à tous les contrôles et aux trois builds Docker.
> JWT utilise AWS-LC ; aucun changement de schéma ni de modes de déploiement.
> Validation distante/publication encore en attente d'autorisation explicite.
> Contrat et limites de ce jalon historique : [CI/GHCR](docs/CI_GHCR.md). Pour PostgreSQL, voir l’état et les limites dans [POSTGRESQL.md](docs/POSTGRESQL.md).
>
> Jalon OIDC (18 octobre 2026) : Code + PKCE S256, découverte/JWKS, identités
> issuer/subject et sessions Core communes aux deux modes Docker.
> Contrat, configuration et limites : [OIDC](docs/OIDC.md). Les exclusions OIDC
> dans les jalons historiques ci-dessous ne décrivent plus ce parcours.

> Extension P1 affiches locales Films : inventaire séparé, route image avec
> session/droits et repli Web. État actuel : [LOCAL_FILM_POSTERS.md](docs/LOCAL_FILM_POSTERS.md).
> Les mentions historiques « images différées » ci-dessous sont remplacées pour les affiches Films.

## Notes d'organisation datées

## Organisation interne du backend — 4 novembre 2026

Les façades `crates/core/src/inventory/mod.rs`, `crates/core/src/nodes/mod.rs`
et `crates/node/src/server/mod.rs` conservent les chemins publics Rust existants.
Leurs sous-modules privés séparent publication/catalogue/livraison, gestion des
Nodes et serveur média, avec des imports explicites et les mêmes instances d'état.
La publication garde sa transaction unique ; les signatures, capacités, gardes
de flux et leases restent avec leurs opérations. Rôles, dépendances, validations
et limites : [modules backend](docs/BACKEND_MODULES.md).

Stockage privé des extensions (25 octobre 2026) : connexions SQLx exclusivement
dans le Core, broker borné via les pipes du worker Wasm, données KV et objets
binaires par blocs dans des tables distinctes de la base existante. Les scopes
s'appuient sur les grants et le compte courant, sans SQL ni chemin guest.
Contrat, quotas et limites multi-Core : [EXTENSION_STORAGE.md](docs/EXTENSION_STORAGE.md).

Jalon J1 (`docs/archive/ARCHITECTURE_ROADMAP.md`, 16 octobre 2026) : découpage effectif du
workspace Rust en trois crates (`crates/core`, `crates/node`, `crates/shared`),
aucune dépendance de `media-node` vers `aether-core` ou `sqlx`, et confinement +
streaming/lecture de descripteurs ouverts (`OpenedFile`) sans réouverture par chemin
(`openat2` sous Linux / `FILE_FLAG_OPEN_REPARSE_POINT` et vérification d'identité de
handle sous Windows).

Extension P1 NFO Films : parsing borné et découverte dans le Node interne,
instantanés éditoriaux/choix Work transactionnels dans Core/SQLite (migration0005).
Le probe technique et le lecteur restent distincts. Voir [LOCAL_FILM_NFO.md](docs/LOCAL_FILM_NFO.md).

Mise à jour scanner Films P1 (16 octobre 2026) : inventaire relationnel SQLite,
jobs locaux et lecture native autorisée implémentés. Le parcours des fichiers
reste dans le Node interne, l'ingestion et le catalogue dans le Core. Le mode
`MEDIA_LIBRARY_ROOT` configure la racine locale du Core ; `MEDIA_LIBRARY_DIR` est la variable de montage hôte de l’exemple Compose. État/limites :
[LOCAL_FILM_SCANNER.md](docs/LOCAL_FILM_SCANNER.md). Les mentions antérieures
« pas de scanner » ci-dessous sont historiques.

État local : le Core persiste les comptes et sessions SQLite, applique les
permissions communes et expose le catalogue issu des bibliothèques locales.
OIDC et le transport multi-Node disposent de contrats et de parcours ciblés ;
leurs limites de déploiement restent documentées dans les preuves associées.
Voir `docs/LOCAL_SESSIONS.md`, `docs/OIDC.md` et
`docs/archive/ci/P2_DOCKER_VALIDATION.md`.

## Arborescence visée en octobre 2026 (dépassée)

## 9. Monorepo visé (créer les modules au fil des besoins)

```text
/
├── AGENTS.md
├── ARCHITECTURE.md
├── .ai/                       # MEMORY, DEV_STATE, ORIGINAL_REQUEST, PROMPT_DEMARRAGE_IA
├── README.md
├── Cargo.toml                 # après initialisation effective
├── apps/web/                  # SvelteKit, frontend indépendant
├── crates/
│   ├── core/                 # Axum, API, identité, catalogues
│   ├── node/                 # scans, lecture et contrôle d'accès
│   ├── media/                # parsing, index, streaming
│   ├── auth/                 # RBAC, local et OIDC
│   ├── database/             # SQLx et migrations
│   └── shared/               # modèles/types/API/brand.rs
├── deploy/                   # à créer au besoin
├── tests/fixtures/           # échantillons synthétiques légaux
└── docs/
    ├── SPECIFICATION.md
    ├── MEDIA_FORMATS.md
    ├── STREAMING_COMPATIBILITY.md
    ├── SECURITY.md
    ├── API.md
    ├── TEST_PLAN.md
    ├── DEVELOPMENT_PLAN.md
    └── DEPLOYMENT.md
```

Ne pas créer tous les dossiers vides pour faire semblant d'avoir terminé l'architecture.


## 10. Choix à **ne pas** figer sans POC

- Video.js 10 vs Shaka Player vs autre moteur évalué de la même façon.
- Outil de démultiplexage, parseur MKV/MP4 et remux/packager ; FFmpeg CLI uniquement si besoin explicite, pas comme prérequis permanent.
- Mode d'association des fichiers externes (manifeste explicite recommandé pour le raw ; règles auto limitées et vérifiables).
- Pistes AV1 élémentaires OBU + Opus raw : grammaire/index et format de packaging résultant ; les schémas d'exemple sont **illustratifs**, pas un standard validé.
- REST/WebSocket/gRPC pour contrôle Node après tests réseau.
- PostgreSQL/Valkey/multi-Core/HA, systèmes de plugins : **futurs**.

## 11. Découpage d'implémentation

Voir `docs/archive/DEVELOPMENT_PLAN.md` (historique). **La première réalisation** est un banc d'essai reproductible de MKV et MP4 AV1+Opus, pas un catalogue complet.

### État P0C Shaka

Le banc Rust sert aussi un MPD fixe et un bundle Shaka5.2.13 préparés hors
lecture. Les flux AV1/Opus sont les copies identiques du témoin MSE conservé.
La comparaison reste un outil P0, sans nouvelle couche produit ni dépendance
FFmpeg de lecture. Voir docs/archive/player-experiments/P0C_SHAKA_EXPERIMENT.md pour mesures et limites.

## État P1 autorisé (15 octobre 2026)

Première intégration locale concrète : apps/web SvelteKit statique, servi par
le backend existant sous /app/ ; pas de service Node permanent. API démo sources/
pistes indépendante du lecteur. Interface Player TypeScript et adaptateur natif
avec remplacement de source borné, pas d'abstraction multi-backends. Marque par
crates/shared/src/brand.rs, repli Web config/brand.ts puis configuration Core.
Préparation FR/EN hors lecture ; streaming réutilise le Node interne P0.
Pas encore de Core produit avec comptes/SQLite/bibliothèques. Les expériences
Shaka/MSE sont conservées séparément et ne sont pas chargées par l'application.
Voir docs/archive/milestones/P1_WEB_INTEGRATION.md ; les comparaisons P0 sont suspendues.

### Direction visuelle P1 v1

Tokens CSS partagés et composants de présentation légers dans apps/web/src/lib/ui.
L'écran principal reste client de Player et de l'API démo existante ; pas de
couplage visuel au remux ou à Shaka/MSE. Illustration originale locale ; la
fixture de lecture reste explicitement une mire. Voir docs/UI_DIRECTION.md.

### Lecteur immersif P1

L’ancien lecteur encadré est remplacé par ImmersivePlayer (cycle de vie/plein écran)
et PlayerControls (présentation et callbacks), reliés par Player/PlaybackState et
PlayerFactory. NativePlayer et API média inchangés. Voir docs/IMMERSIVE_PLAYER.md.

### Premier catalogue P1 de fixtures (15 octobre 2026)

Le Core ajoute `/api/v1/catalog` et `/api/v1/catalog/{id}` : associations
explicites Work / Edition / MediaVersion / MediaSource vers les assets et Tracks
déjà inventoriés. Films et séries sont séparés ; une série expose saisons et
épisodes, sans aplatir ses épisodes dans les films. Recherche, tri et pagination
bornée passent par l'API. Ces associations de fixtures ne sont pas persistées.

Le Web ajoute cinq routes statiques et des fiches par paramètre `work`, avec
composants de catalogue séparés de l'API et du moteur Player existant. Le build
externalise le bootstrap de chaque page pour les accès directs sous CSP.
Pas de SQLite, scanner ou comptes ajouté : les bibliothèques personnelles
restent bloquées avant bootstrap, sessions et autorisation backend.
Périmètre vérifié et prochaine étape : docs/archive/milestones/CATALOGUE_P1.md.

Validation locale : 15 tests Rust, check Web 0/0, lint, 8 tests Vitest et build
réussis ; parcours catalogue et non-régression lecteur sous Chrome headless
réussis, dont accès directs sous CSP et pagination simulée bornée à 24 cartes.
Preuves docs/evidence/2026-10-15/catalogue/. Cela ne mesure pas un vrai catalogue
à grande échelle et n'autorise pas de bibliothèque personnelle.

## Jalon identité local P1 livré le 16 octobre 2026

Le module identity du Core persiste les comptes avec SQLx/SQLite, applique les
migrations embarquées et fournit un bootstrap CLI local. La séparation compte /
credential local prépare les futurs liens OIDC par issuer+subject et sessions
par user_id ; ces mécanismes ne sont pas implémentés. Aucun nouvel endpoint.
Voir docs/LOCAL_ADMIN.md et .ai/MEMORY.md pour preuves et limites.

## Bibliothèques locales P1 — 16 octobre 2026

Registre Library/Node/grants SQLite et administration Web implémentés sur fixtures.
La validation de racine reste dans node.rs, sans scanner. Core autorise chaque
requête via SQLite ; le catalogue éditorial reste une association Rust explicite
jusqu'au scanner/ingestion. Un Node local, aucun transport distant ajouté.
Voir docs/LIBRARIES_AND_SCANNER.md pour associations partagées et limites.

## P2 — maintien des deux modes et transport interne

Le standalone garde Core + LocalNode + Web dans un seul processus/conteneur.
Le distribué garde un Core/SQLite et plusieurs Nodes Rust, chacun avec son
inventaire et ses médias `ro`. Les accès directs et le relais restent proposés.
Pour conserver la révocation P1, chaque nouvelle requête directe vérifie aussi
son autorisation au Core ; le média reste envoyé par le Node au navigateur.
L'indisponibilité Core refuse les nouvelles requêtes directes. La communication
interne sortante partage un connecteur HTTPS vérifié et une politique explicite
d'autorités/réseau ; la terminaison TLS peut être assurée par un proxy de confiance.
Contrat, limites et preuves : [P2 Docker](docs/archive/ci/P2_DOCKER_VALIDATION.md).
