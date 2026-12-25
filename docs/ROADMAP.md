# Feuille de route vers une version aboutie — 6 décembre 2026

Feuille de route proposée le 6 décembre 2026 et soumise à validation. Elle part de l'état réel du
dépôt à cette date : `develop` en `v0.2.3-beta.26`, 130 commits d'avance sur `main`, dernière
version stable `v0.2.2` (10 novembre 2026). Une phase n'est lancée que sur demande explicite ;
chaque case cochée doit renvoyer à un commit ou à un test réellement exécuté.

**Exigence transverse (décision du 6 décembre 2026) : toute la cryptographie d'Aether doit être
post-quantique.** Voir la [phase 1](#phase-1--cryptographie-post-quantique) et l'invariant
correspondant dans [`AGENTS.md`](../AGENTS.md).

## Vue d'ensemble

| Phase | Objectif | Version cible |
| --- | --- | --- |
| 0 | Sortir la v1.0 stable | 1.0.0 |
| 1 | Cryptographie post-quantique | 1.1 (formats préparés dès 1.0 si possible) |
| 2 | Performance mesurée | 1.1 |
| 3 | Lecture | 1.1 – 1.2 |
| 4 | Applications clientes (mobile d'abord) | 1.1 – 1.2 |
| 5 | Mode distribué Core + Media Nodes supporté | 1.2 |
| 6 | Fonctions produit et documentation utilisateur | 1.2 |
| 7 | Sécurité avant exposition Internet | continu, bilan avant 1.2 |
| 8 | Multi-Core haute disponibilité | 2.0 |

Hors périmètre volontaire : TV en direct / enregistrement, photos, compatibilité avec l'API Jellyfin.

---

## Phase 0 — Sortir la v1.0 stable

- [ ] Gel fonctionnel de `develop` : correctifs uniquement jusqu'au tag.
- [ ] Mise à niveau réelle `v0.2.2` → 1.0 sur une copie de base : migrations, chiffrement
      obligatoire des sauvegardes ([`UPGRADE_1.0.md`](UPGRADE_1.0.md)), restauration.
- [ ] Suite complète sur PostgreSQL (la production tourne sur PostgreSQL ; plusieurs régressions
      récentes venaient de SQL valide sous SQLite seulement).
- [ ] Compatibilité de l'application Android 0.2.1 publiée avec le nouveau Core.
- [x] README aligné sur l'état réel (musique, rendu ASS, limites).
- [ ] Fusion `develop` → `main`, tag `v1.0.0`, images GHCR.
- [x] Ménage (25 décembre 2026) : worktrees `claude/*` terminés, branches Dependabot devenues obsolètes.

**Fini quand :** `v1.0.0` publiée, mise à niveau et restauration prouvées sur SQLite et PostgreSQL.

## Phase 1 — Cryptographie post-quantique

### Principe

Deux menaces distinctes :

1. **« Récolter maintenant, déchiffrer plus tard »** : un trafic enregistré aujourd'hui sera
   déchiffrable par un ordinateur quantique. Parade : échange de clés **hybride** classique + ML-KEM
   (FIPS 203), par exemple `X25519MLKEM768` en TLS 1.3. C'est la priorité.
2. **Falsification de signatures** : une signature Ed25519/ECDSA/RSA pourra être forgée. Parade :
   signatures **hybrides** Ed25519 + ML-DSA-65 (FIPS 204), les deux devant être valides.

Le symétrique et les hachages restent sûrs avec des tailles suffisantes (Grover divise la sécurité
par deux) : clés de 256 bits, SHA-256 ou mieux, Argon2id. L'hybride est la règle : on ne retire
jamais la partie classique tant que les implémentations post-quantiques sont jeunes.

### Inventaire au 6 décembre 2026

| Usage | Implémentation actuelle | Statut PQ | Action |
| --- | --- | --- | --- |
| Sauvegardes chiffrées | HKDF-SHA256 + ChaCha20-Poly1305 (`backup_bundle.rs`) | Sûr (symétrique 256 bits) | Vérifier l'entropie de la clé et des sels ; aucune autre action |
| Mots de passe | Argon2id | Sûr | Aucune |
| Preuves Core ↔ Node, jetons de flux | HMAC-SHA256 | Sûr (clé ≥ 256 bits) | Audit des longueurs de clés et jetons |
| Jetons de session, CSRF, appairage | aléatoire système | Sûr si ≥ 256 bits | Audit des longueurs |
| Sortant du Core (TMDb, *arr, OIDC, dépôts d'extensions) | `reqwest` + rustls 0.23 + aws-lc-rs | Hybride `X25519MLKEM768` en premier choix, prouvé le 14 décembre 2026 (étape 1.2) ; effectif si le service le propose | Fait |
| Core → PostgreSQL | `sqlx` rustls aws-lc-rs | Hybride seulement si le serveur PG le propose (OpenSSL ≥ 3.5) | Documenter, test d'intégration |
| Core → SMTP | `lettre` rustls aws-lc-rs | Dépend du serveur SMTP | Documenter |
| Node ↔ Core (transport, les deux sens) | rustls + aws-lc-rs depuis le 7 décembre 2026 (étape 1.3) | Hybride `X25519MLKEM768` en premier choix ; effectif si le proxy en face le propose | Fait ; reste à le prouver entre deux machines (phase 5) |
| Applications (Android, iOS, desktop) via `crates/client` | rustls + aws-lc-rs depuis le 14 décembre 2026 (étape 1.2) | Hybride pour les appels à l'API ; affiches, flux vidéo et WebSocket des applications passent par la pile TLS de la plateforme | Compiler et prouver sur appareil (1.4) |
| Signatures d'extensions et des dépôts | Ed25519, ou Ed25519 + ML-DSA-65 depuis le 14 décembre 2026 (étape 1.5) | Hybride acceptée et vérifiée ; le catalogue publié est encore signé Ed25519 seul | Activer la clé ML-DSA du catalogue, puis refuser Ed25519 seul |
| Passkeys (WebAuthn) | ES256, Ed25519, RS256 | Non PQ, dépend des authentificateurs | Accepter ML-DSA (COSE) dès qu'authentificateurs et navigateurs le proposent |
| Jetons OIDC du fournisseur | RS256/384/512, ES256 vérifiés | Non PQ, choisi par le fournisseur | Accepter ML-DSA (JOSE) quand les fournisseurs le publient |
| TOTP (MFA) | HMAC-SHA1 (RFC 6238) | Sûr en pratique ; imposé par les applications d'authentification | Aucune |
| Navigateur → Aether | TLS du proxy inverse | Dépend du proxy | Guide : Caddy récent, Nginx/Traefik avec OpenSSL ≥ 3.5 ou Go récent ; vérifier Synology DSM |
| Certificats TLS publics | ECDSA/RSA (Let's Encrypt, etc.) | Non PQ, aucun certificat PQ dans la PKI web à ce jour | Suivi ; non bloquant contre la récolte de trafic |

### Travaux

- [x] **1.1 Audit** : longueur de toutes les clés, jetons et sels ; aucun secret symétrique < 256 bits.
      Fait le 7 décembre 2026 (branche `claude/pq-1.1-secret-lengths`), bilan ci-dessous.
- [x] **1.2 TLS hybride côté Aether** : un seul fournisseur crypto (aws-lc-rs) dans le Core, le Node
      et `crates/client`, `X25519MLKEM768` en premier choix ; test qui échoue si le groupe négocié
      n'est pas hybride face à un serveur qui le propose.
      Fait le 14 décembre 2026 (branche `claude/pq-1.2-hybrid-tls`) : `crates/client` quitte `ring`
      (TLS et vérificateur SSO) ; rustls n'a plus de fournisseur `ring` dans le workspace. Tests :
      `crates/client/tests/tls.rs` et `crates/core/tests/tls_outbound.rs`. La compilation des
      applications complètes reste l'étape 1.4.
- [x] **1.3 Node → Core** : remplacer `tokio-native-tls` par rustls, sans changer le protocole Node.
      Fait le 7 décembre 2026 (branche `claude/pq-1.3-node-rustls`) : rustls 0.23 + aws-lc-rs,
      `X25519MLKEM768` puis X25519, P-256, P-384 ; OpenSSL et `native-tls` ne sont plus dans le
      workspace. Tests réels dans `crates/node/tests/internal_transport.rs` : groupe hybride
      négocié face à un serveur qui le propose (le test échoue si X25519 passe devant),
      repli X25519 face à un serveur classique, chaîne non fiable, certificat expiré et nom
      d'hôte refusés. L'ancien test de chaîne, ignoré faute de script de certificats, tourne
      désormais à chaque `cargo test` (certificats éphémères générés par `rcgen`).
- [ ] **1.4 Applications** : build Android et iOS avec le fournisseur PQ, preuve sur appareil réel.
- [ ] **1.5 Signatures d'extensions hybrides** : format v2 Ed25519 + ML-DSA-65 ; le Core accepte v1
      et v2 pendant la transition, puis refuse v1 après une version annoncée ; outil
      `extension-pack` et CI du dépôt d'extensions mis à jour.
      Format, Core, `extension-pack` et scripts du dépôt d'extensions faits le 14 décembre 2026
      (branche `claude/pq-1.5-hybrid-signatures` ; tests `publisher_turns_hybrid_keeping_private_data_and_rollback`
      et `versioned_catalogue_installs_zip_assets_and_older_versions`). Reste : créer la clé ML-DSA du catalogue et le secret
      `ML_DSA_PRIVATE_KEY`, puis annoncer le refus d'Ed25519 seul.
- [ ] **1.6 Proxy inverse** : guide et contrôle dans l'interface d'administration indiquant si la
      connexion du navigateur courant est hybride (quand l'information est disponible).
- [x] **1.7 Documentation** : section post-quantique dans [`SECURITY.md`](SECURITY.md), avec ce qui
      est garanti par Aether et ce qui dépend de tiers (fournisseur OIDC, authentificateurs,
      proxy, serveurs externes, PKI).
      Fait le 14 décembre 2026 ; à tenir à jour après 1.4 et 1.6.

### Bilan de l'audit 1.1 (7 décembre 2026)

Corrigé : `random_secret_hex` (`crates/shared`) et `random_token` (Core) concaténaient deux
UUIDv4, soit 244 bits aléatoires seulement (6 bits fixes par UUID). Ils tirent désormais 32 octets
du générateur du système (même format : 64 caractères hexadécimaux, aucun changement de contrat).
Cela couvre les sessions, clés d'API, jetons OIDC (`state`, `nonce`, PKCE), Quick Connect, défis
MFA, jeton d'initialisation du premier administrateur, moitiés de secret et secrets
Core ↔ Node (rotation comprise) et jetons d'enrôlement `mnet_`. La clé HMAC du cache des réglages
d'extensions venait d'un seul UUID (122 bits) : elle est maintenant générée sur 256 bits. Test :
`random_secrets_carry_256_random_bits` (`crates/shared/src/protocol.rs`).

| Secret | Taille | Verdict |
| --- | --- | --- |
| Clé de sauvegarde, sel, clé dérivée HKDF | 32 octets chacun | Conforme |
| Défis WebAuthn, vérificateur PKCE des applications (`crates/client`) | 32 octets | Conforme |
| Secret Core ↔ Node dérivé (HMAC-SHA256) | 256 bits | Conforme ; sa force dépend aussi du secret d'appairage ci-dessous |
| Secret d'appairage Node `MEDIA_NODE_PAIRING_TOKEN` (choisi par l'administrateur) | ≥ 24 octets exigés | 24 à 31 octets encore acceptés pour ne pas bloquer les Nodes déjà appairés, avec avertissement au démarrage ; la documentation demande désormais `openssl rand -hex 32`. Refus sous 32 octets à décider pour une version annoncée |
| `MEDIA_BOOTSTRAP_TOKEN` fourni par l'administrateur | non borné | Usage unique, limité en débit ; la valeur générée par défaut fait 256 bits |
| Secret de webhook sortant (choisi par l'administrateur) | ≥ 32 caractères | Secret partagé avec un tiers, laissé à l'administrateur |
| Nonces anti-rejeu Core ↔ Node (`random_nonce_hex`), jetons de bail et de verrou | 122 bits (UUIDv4) | Unicité seulement, pas un secret : conforme |
| Codes de secours MFA (56 bits), code Quick Connect (8 caractères hex) | courts | Saisis à la main, à usage unique, expirants et limités en débit : la recherche est en ligne, Grover ne s'applique pas. Conservés |
| Secret TOTP | 20 octets | Format RFC 6238 imposé par les applications d'authentification |
| Coffre hors ligne du navigateur | AES-GCM 256, PBKDF2-SHA256 310 000 itérations, sel 16 octets | Conforme (le sel n'est pas un secret) |

**Limite honnête :** Aether peut rendre post-quantique tout ce qu'il contrôle des deux côtés
(Core, Node, applications, extensions, sauvegardes). Il ne peut pas l'imposer aux tiers : il
négocie l'hybride quand l'autre extrémité le propose et documente le reste.

**Fini quand :** toutes les liaisons dont Aether contrôle les deux extrémités négocient un groupe
hybride (prouvé par test), les extensions sont signées en hybride, et `SECURITY.md` liste les
dépendances tierces restantes.

## Phase 2 — Performance mesurée

- [ ] Catalogue, recherche et accueil à environ 50 000 œuvres sous PostgreSQL : objectif p95 fixé,
      banc reproductible ([`SQL_PERFORMANCE.md`](SQL_PERFORMANCE.md)).
- [ ] Délai avant première image et seek : lecture directe, HLS, transcodage de secours.
- [ ] Démarrage à froid et mémoire du Core sur NAS ARM.
- [ ] Scan incrémental d'une grande bibliothèque : durée, E/S, surveillance des dossiers.
- [ ] Endpoint de métriques (format Prometheus, authentifié) pour suivre ces chiffres dans le temps.

**Fini quand :** chaque mesure a un chiffre avant/après reproductible, aucun gain annoncé sans mesure.

## Phase 3 — Lecture

- [ ] Débit adaptatif dans le navigateur : HLS segmenté multi-débit au lieu d'un transcodage relancé
      à chaque seek ou changement de qualité ([`HLS.md`](HLS.md)).
- [ ] Choix automatique de version fondé sur le décodage réellement observé, pas seulement déclaré.
- [ ] Cas limites : AV1/Opus multipistes, HDR, sous-titres forcés.

## Phase 4 — Applications clientes (mobile d'abord)

- [ ] Android 1.0 alignée sur le Core ; publication Play Store et/ou F-Droid.
- [ ] iOS / tvOS : build CI macOS, TestFlight, essai sur appareil réel.
- [ ] Desktop : installeur signé et mise à jour automatique.
- [ ] TV Samsung/LG et Roku : essais sur téléviseurs réels, soumission aux stores.
- [ ] Retirer l'API « profils » inutilisée (remplacée par le multi-comptes).

## Phase 5 — Mode distribué Core + Media Nodes supporté

- [ ] TLS hybride entre machines (dépend de la phase 1), tests de coupure réseau, reprise après panne.
- [ ] Guide d'exploitation et passage du statut « expérimental » à « supporté ».

## Phase 6 — Fonctions produit et documentation utilisateur

- [ ] Musique enrichie : pochettes, pages artiste et album (vérifier l'existant dans `music.rs`).
- [ ] Extensions exécutables WASM prêtes pour la production.
- [ ] Guide utilisateur et guide administrateur issus des documents techniques actuels.

## Phase 7 — Sécurité avant exposition Internet

- [ ] Fuzzing des formats lus depuis les fichiers : NFO, ASS, sorties `ffprobe`, playlists.
- [ ] Audit externe des routes publiques et de l'authentification.

## Phase 8 — Multi-Core haute disponibilité (2.0)

- [ ] Étapes 7 et 8 de [`MULTI_CORE_ROADMAP.md`](MULTI_CORE_ROADMAP.md) : effets externes
      réserver/exécuter/confirmer, chaos avec deux processus Core réels.
- [ ] Preuves des étapes 1 à 6 avec deux processus distincts.

Ne jamais présenter le multi-Core comme prêt pour la production avant la fin de cette phase.
