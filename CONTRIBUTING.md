# Guide de contribution à Aether

Merci de votre intérêt pour **Aether** ! Ce projet vise à concevoir une plateforme multimédia **100 % auto-hébergeable et open source**, inspirée de l'ergonomie de streaming moderne, sans dépendance externe et capable de coexister en lecture seule avec d'autres serveurs comme Jellyfin.

Pour préserver la cohérence, la sécurité et la qualité du code, chaque contribution doit respecter les principes ci-dessous.

---

## 1. Principes fondamentaux et règles non négociables

Avant de proposer des modifications, prenez connaissance des règles d'architecture et de produit :

1. **Priorités :** elles sont dans la [feuille de route](docs/ROADMAP.md). Performance et fiabilité du mode autonome passent avant les nouvelles fonctions.

2. **Rôles stricts :**
   - Seuls deux rôles sont autorisés : `administrator` et `user`.
   - **Aucun rôle `guest` ou invité implicite.**

3. **Intégrité des bibliothèques médias :**
   - Les médias sont montés en **lecture seule (`:ro`)**.
   - Aether ne modifie jamais les fichiers sources, tags ou structures de dossiers existants.

4. **Pas de transcodage vidéo obligatoire :**
   - Le système doit fonctionner sur du matériel économe sans iGPU (ex. Synology DS1522+). La priorité est le Direct Play ou le remux léger sans réencodage vidéo.

5. **Neutralité du nom de marque :**
   - "Aether" est un nom de code temporaire. Aucune référence de marque ne doit figurer dans les chemins API, schémas de base de données, variables d'environnement (`MEDIA_*`) ou types métier.

6. **Fixtures et droits :**
   - Aucun contenu sous droits d'auteur, fichier protégé ou contournement de DRM n'est accepté dans le dépôt. Seuls les médias synthétiques générés légalement sont admis.

---

## 2. Déroulement d'une contribution

### Workflow Git

1. **Forkez** le dépôt et clonez votre copie locale.
2. Créez une branche thématique dédiée :
   ```bash
   git checkout -b feature/ma-fonctionnalite
   # ou
   git checkout -b fix/mon-correctif
   ```
3. Effectuez vos modifications de manière atomique et documentée.
4. Assurez-vous que l'ensemble des vérifications locales réussissent (voir ci-dessous).
5. Ouvrez une **Pull Request** vers la branche `develop` en remplissant soigneusement le template de PR.

---

## 3. Exigences de qualité et commandes de test

Toute modification Rust doit satisfaire sans avertissement les vérifications suivantes :

```bash
# Vérification du formatage
cargo fmt --all --check

# Analyse statique stricte (aucun warning toléré)
cargo clippy --locked --workspace --all-features --all-targets -- -D warnings

# Exécution des tests unitaires et d'intégration
cargo test --locked

# Audit de sécurité des dépendances
cargo audit
```

### Frontend (SvelteKit) et tests navigateur (Node.js en dev/CI uniquement)

En **production** (binaire et images Docker), le frontend SvelteKit est précompilé statiquement (`adapter-static`) et servi directement par le Core Rust : **aucun processus Node.js permanent** n'est exécuté.

En **développement et en CI**, **Node.js et npm sont en revanche requis** pour :
- construire les fichiers statiques du frontend (`npm run build`) ;
- exécuter les vérifications TypeScript/Svelte, le linter et les tests unitaires Vitest ;
- lancer les tests E2E navigateur (Playwright).

```bash
cd apps/web
npm ci
npm run check
npm run lint
npm test
npm run build
npm audit
```

---

## 4. Documentation

- Toute modification de contrat d'API doit être reflétée dans [`docs/API.md`](docs/API.md).
- Tout nouveau test ou jalon doit être documenté avec ses preuves d'exécution dans le document du domaine concerné et [`docs/TEST_PLAN.md`](docs/TEST_PLAN.md).
- L'[index de la documentation](docs/README.md) mène aux documents d'architecture ; [`AGENTS.md`](AGENTS.md) contient les règles communes.
