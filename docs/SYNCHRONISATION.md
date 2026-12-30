# Synchronisation avec Jellyfin et letterbox

Chaque membre garde ses vus, ses reprises, ses notes et ses favoris d'accord avec d'autres logiciels, dans les deux
sens ou dans un seul. Tout se règle au même endroit : Paramètres, Synchronisation.

| | Jellyfin (10.9 ou plus récent) | letterbox (Tavunote) |
| --- | --- | --- |
| Qui appelle | Aether appelle Jellyfin | letterbox appelle Aether |
| Relier | l'administrateur donne l'adresse une fois, chacun saisit un code dans son Jellyfin | dans letterbox, « Suivi », puis approuver le code dans Aether |
| Échangé | vus, reprises de lecture, notes, favoris | vus, notes, favoris |
| Choix du sens | Aether | Aether |

## Règles

Trois états sont comparés : le nôtre, le leur et le dernier sur lequel les deux étaient d'accord. Le côté qui s'en est
écarté est suivi, si le sens choisi le permet (`crates/core/src/jellyfin/rules.rs`).

- **Première liaison** : rien ne se perd. Chaque côté reçoit ce que seul l'autre avait. Noté différemment des deux
  côtés, la note d'Aether l'emporte, sauf en « Jellyfin vers Aether ».
- **Retirer** : ce qui est retiré dans Aether l'est aussi en face. L'inverse n'efface rien ici : un serveur réinstallé
  revient vide, et l'on décoche un film pour le revoir.
- **Reprises** : la lecture la plus récente l'emporte. Les seuils de reprise d'Aether s'appliquent.
- **Changer de sens** repart d'une feuille blanche : ce qui avait été retiré entre-temps ne part pas d'un coup.
- **Délier** n'efface rien, d'aucun côté.

## Rapprochement avec Jellyfin

Par numéro TMDB, IMDb ou TVDB, puis par titre et année identiques. Un épisode suit sa série, par saison et numéro. Seuls
les titres que le membre peut voir dans Aether sont comparés. L'écran indique combien de titres de Jellyfin sont absents
d'Aether.

## Rythme

- Un passage complet par heure, et tout de suite avec « Synchroniser ».
- Entre deux, toutes les cinq minutes, seulement les derniers titres lus dans Jellyfin et ceux qui ont changé dans Aether.
- Rien n'est écrit quand rien n'a changé. Un titre en cours de lecture dans Aether est laissé tranquille.
- En PostgreSQL, un seul Core synchronise à la fois.

## Sécurité

- Aether ne voit jamais le mot de passe Jellyfin : il passe par la connexion rapide (Quick Connect).
- Seul l'administrateur choisit l'adresse appelée. Elle suit les règles des connexions Radarr et Sonarr : pas de
  redirection, adresses de métadonnées refusées, classe d'adresse figée.
- Le jeton reçu est gardé dans la base, comme les clés de Radarr et Sonarr, et donc dans ses sauvegardes. Jellyfin ne sait
  pas en limiter la portée ; délier le rend. Il figure sous « Aether » dans les appareils de Jellyfin.

## Limites

- La musique, les collections et les listes de lecture ne sont pas échangées.
- Jellyfin garde les notes sans les montrer dans son interface web.
- Un membre a un seul compte Jellyfin relié, et le serveur n'en connaît qu'un.

## Tests

```bash
cargo test -p aether-core --lib jellyfin::   # règles, liaison et passages contre un faux Jellyfin
cargo test -p aether-core --lib sync::       # journal relié et choix du sens
```

`postgres_both_ways` (ignoré par défaut) rejoue le même parcours sur PostgreSQL 19 avec `MEDIA_TEST_POSTGRES_URL`.
