# Index de la documentation Aether

Point d'entrée thématique de `docs/`. Les documents datés peuvent décrire un état ancien ; le code et les tests réellement exécutés déterminent le comportement actuel. Voir [`AGENTS.md`](../AGENTS.md).

## Références et contexte (chemins stables)

| Document | Rôle |
| --- | --- |
| [`../AGENTS.md`](../AGENTS.md) | Invariants et méthode de contribution des agents ; pas de mission par défaut |
| [`ROADMAP.md`](ROADMAP.md) | Feuille de route vers une version aboutie (6 décembre 2026), dont la cryptographie post-quantique |
| [`MEDIA_FORMATS.md`](MEDIA_FORMATS.md) | Modèle des pistes et formats |
| [`STREAMING_COMPATIBILITY.md`](STREAMING_COMPATIBILITY.md) | Preuves de lecture observées |
| [`SECURITY.md`](SECURITY.md) | Modèle de menaces et authentification |
| [`API.md`](API.md) | Contrats d'API provisoires |
| [`TEST_PLAN.md`](TEST_PLAN.md) | Vérifications et jeux d'essai |

## Démarrer

- [`../README.md`](../README.md) : présentation, installation rapide, fonctionnalités.
- [`INSTALLATION_LOCALE.md`](INSTALLATION_LOCALE.md) : installer Aether sur un PC Windows.
- [`LOCAL_ADMIN.md`](LOCAL_ADMIN.md) : SQLite et premier administrateur local.
- [`PRODUCT_FEATURES.md`](PRODUCT_FEATURES.md) : fonctions produit livrées.
- [`../CONTRIBUTING.md`](../CONTRIBUTING.md) et [`../CODE_OF_CONDUCT.md`](../CODE_OF_CONDUCT.md) : contribution et conduite.

## Architecture

- [`DISTRIBUTED_TASKS.md`](DISTRIBUTED_TASKS.md), [`SCHEDULED_TASKS.md`](SCHEDULED_TASKS.md), [`AUTOMATION.md`](AUTOMATION.md) : moteur de tâches, planification, automatisation événementielle.
- [`MULTI_NODE_RELIABILITY.md`](MULTI_NODE_RELIABILITY.md) : un Core, plusieurs Media Nodes — audit, correctifs, mesures avant/après, limites.
- [`MULTI_CORE.md`](MULTI_CORE.md), [`MULTI_CORE_READINESS.md`](MULTI_CORE_READINESS.md) et [`MULTI_CORE_ROADMAP.md`](MULTI_CORE_ROADMAP.md) : préparation de plusieurs Core (expérimental) et feuille de route.
- [`POSTGRESQL.md`](POSTGRESQL.md), [`SQL_PERFORMANCE.md`](SQL_PERFORMANCE.md) : PostgreSQL facultatif, performance SQL du catalogue.
- [`API.md`](API.md) et [`extensions-v1.openapi.json`](extensions-v1.openapi.json) : contrats d'API.

## Média, bibliothèques et streaming

- Formats et lecture : [`MEDIA_FORMATS.md`](MEDIA_FORMATS.md), [`STREAMING_COMPATIBILITY.md`](STREAMING_COMPATIBILITY.md), [`STREAMING_PERFORMANCE.md`](STREAMING_PERFORMANCE.md), [`STREAMING_SYSTEM_BENCHMARK.md`](STREAMING_SYSTEM_BENCHMARK.md), [`NAS_PLAYBACK_DIAGNOSTICS.md`](NAS_PLAYBACK_DIAGNOSTICS.md), [`PLAYBACK_DIAGNOSTICS.md`](PLAYBACK_DIAGNOSTICS.md).
- Pistes et sources séparées : [`SEPARATED_MEDIA.md`](SEPARATED_MEDIA.md), [`PLAYER_TRACK_PREPARATION.md`](PLAYER_TRACK_PREPARATION.md).
- Sous-titres, images, vignettes : [`SUBTITLE_ASS_RENDERING.md`](SUBTITLE_ASS_RENDERING.md), [`OPENSUBTITLES.md`](OPENSUBTITLES.md), [`CHAPTER_IMAGES.md`](CHAPTER_IMAGES.md), [`TRICKPLAY.md`](TRICKPLAY.md), [`ARTWORK_ROTATION.md`](ARTWORK_ROTATION.md), [`INTRO_SKIPPER.md`](INTRO_SKIPPER.md).
- Bibliothèques et scanner : [`LIBRARIES_AND_SCANNER.md`](LIBRARIES_AND_SCANNER.md), [`LIBRARY_FOLDERS.md`](LIBRARY_FOLDERS.md), [`LIBRARY_OPTIONS.md`](LIBRARY_OPTIONS.md).
- Films locaux : [`LOCAL_FILM_SCANNER.md`](LOCAL_FILM_SCANNER.md), [`LOCAL_FILM_NFO.md`](LOCAL_FILM_NFO.md), [`LOCAL_FILM_POSTERS.md`](LOCAL_FILM_POSTERS.md).
- Catalogue, musique et usages : [`CATALOGUE_PRESENTATION.md`](CATALOGUE_PRESENTATION.md), [`PLAYLISTS_AND_MUSIC.md`](PLAYLISTS_AND_MUSIC.md), [`RECOMMENDATIONS.md`](RECOMMENDATIONS.md), [`NOTIFICATIONS.md`](NOTIFICATIONS.md), [`SYNCPLAY.md`](SYNCPLAY.md).

## Sécurité et comptes

- [`SECURITY.md`](SECURITY.md) : modèle de menaces et règles d'authentification (la politique de signalement est dans [`../SECURITY.md`](../SECURITY.md)).
- [`OIDC.md`](OIDC.md) : SSO OpenID Connect.
- [`LOCAL_SESSIONS.md`](LOCAL_SESSIONS.md) : sessions locales et jalon OIDC.
- [`ADMIN_ACCESS.md`](ADMIN_ACCESS.md), [`ADMIN_USERS.md`](ADMIN_USERS.md) : groupes, clés API, comptes.

## Administration et déploiement

- Console : [`ADMIN_OVERVIEW.md`](ADMIN_OVERVIEW.md), [`ADMIN_CONSOLE.md`](ADMIN_CONSOLE.md), [`ADMIN_DEPLOYMENT.md`](ADMIN_DEPLOYMENT.md).
- Sauvegardes : [`ADMIN_BACKUPS.md`](ADMIN_BACKUPS.md) (planification), [`BACKUP_BUNDLE.md`](BACKUP_BUNDLE.md) (format du paquet), [`BACKUP_RESTORE.md`](BACKUP_RESTORE.md) (restauration), [`BACKUP_RECOVERY.md`](BACKUP_RECOVERY.md) (récupération).
- Déploiement : [`DEPLOYMENT_DOCKER.md`](DEPLOYMENT_DOCKER.md), [`DEPLOYMENT_SYNOLOGY.md`](DEPLOYMENT_SYNOLOGY.md).
- Publication : [`CI_GHCR.md`](CI_GHCR.md), [`RELEASES_AND_VERSIONING.md`](RELEASES_AND_VERSIONING.md), [`GITHUB_GOVERNANCE_AND_MIGRATION.md`](GITHUB_GOVERNANCE_AND_MIGRATION.md).
- Réglages : [`SETTINGS_AND_REFRESH.md`](SETTINGS_AND_REFRESH.md), [`PREFERENCES.md`](PREFERENCES.md), [`SYNCHRONISATION.md`](SYNCHRONISATION.md).
- Métadonnées traduites par compte : [`METADATA_LOCALIZATION.md`](METADATA_LOCALIZATION.md).
- Stockage en lecture seule, caches, NFO, identifiants et renommages : [`STORAGE_AND_CACHES.md`](STORAGE_AND_CACHES.md).
- Interface bilingue, langues séparées, formats et caches : [`I18N.md`](I18N.md).

## Extensions (plugins)

- [`EXTENSIONS_API.md`](EXTENSIONS_API.md) et [`extensions-v1.openapi.json`](extensions-v1.openapi.json) : API v1.
- [`EXTENSION_REPOSITORIES.md`](EXTENSION_REPOSITORIES.md), [`STARTUP_AND_PLUGIN_CATALOGUE.md`](STARTUP_AND_PLUGIN_CATALOGUE.md) : dépôts et catalogue.
- [`EXTENSION_STORAGE.md`](EXTENSION_STORAGE.md) et [`PLUGIN_STORAGE.md`](PLUGIN_STORAGE.md) : stockage des extensions (deux angles, à lire ensemble).
- [`PLUGIN_UPDATE_LIFECYCLE.md`](PLUGIN_UPDATE_LIFECYCLE.md), [`PLUGIN_SETTINGS_AND_COLLECTIONS.md`](PLUGIN_SETTINGS_AND_COLLECTIONS.md) : mises à jour, paramètres, collections.
- [`CORE_PLUGIN_RESPONSIBILITIES.md`](CORE_PLUGIN_RESPONSIBILITIES.md) : matrice Core / extensions, duplications confirmées et feuille de route.

## Player et UX

- [`UI_DIRECTION.md`](UI_DIRECTION.md) : système de design durable.
- [`IMMERSIVE_PLAYER.md`](IMMERSIVE_PLAYER.md) : lecteur immersif.
- [`NAVIGATION_PERFORMANCE.md`](NAVIGATION_PERFORMANCE.md), [`RESPONSIVENESS_AND_ARTWORK.md`](RESPONSIVENESS_AND_ARTWORK.md), [`WEB_PERFORMANCE.md`](WEB_PERFORMANCE.md) : réactivité et performances Web.
- [`PWA.md`](PWA.md) : PWA et hors ligne.

## Tests et CI

- [`TEST_PLAN.md`](TEST_PLAN.md) : plan de tests de référence.
- [`MANUAL_BROWSER_CHECKS.md`](MANUAL_BROWSER_CHECKS.md) : vérifications humaines restantes.
- [`CI_GHCR.md`](CI_GHCR.md) : CI et publication GHCR.
- `evidence/` : sortie locale des bancs navigateur et de la CI (rapports, captures), **ignorée par Git** depuis le 30 novembre 2026. Les preuves d'octobre–novembre 2026 citées par chemin dans les documents restent consultables dans l'historique Git (avant le commit qui les a supprimées).

## Rapports supprimés

Les missions, audits, expériences et jalons d'octobre–novembre 2026 (ancien dossier `archive/`) ont été supprimés le
25 décembre 2026. Ils restent lisibles dans l'historique Git, [au commit `98dc878`](https://github.com/maelmoreau21/Aether/tree/98dc878/docs/archive) ;
les liens des documents vivants y pointent.

## Conventions de documentation (CONTRIBUTING-docs)

- **Langue** : français, ton factuel ; distinguer ce qui est exécuté, non exécuté et non vérifié. Ne pas déduire une réalisation d'un plan.
- **Nommage** : `MAJUSCULES_AVEC_UNDERSCORES.md`, nom par domaine (`LIBRARY_OPTIONS.md`). Un document vivant n'a **pas** de date dans son nom ; sa date de dernière mise à jour figure dans le texte si utile.
- **Rapport daté** : le résultat utile va dans le document vivant du domaine ; le rapport lui-même n'est pas versionné.
- **Document périmé** : reporter ce qui reste vrai dans un document vivant, puis le supprimer. L'historique Git le conserve.
- **Après un déplacement** : corriger tous les liens entrants (`*.md`, scripts, `.github/`, code) et ajouter le document à l'index ci-dessus. Vérifier que les liens relatifs Markdown résolvent.
- **Références** : ne déplacer les chemins actifs qu'après vérification de tous leurs consommateurs ; l'historique peut être réorganisé si ses liens sont mis à jour.
- **Preuves** : les scripts écrivent journaux et captures dans `evidence/<date>/<sujet>/`, non versionné. Un document résume le résultat (commande, date, réussite/échec, limites) ; il ne committe pas les captures.
- **Secrets** : aucune clé, jeton ni mot de passe réel dans la documentation.
- **Doublons** : privilégier un renvoi croisé à une fusion risquée ; en cas de contenu réellement redondant, fusionner dans le document vivant et supprimer l'ancien.
