# Cinema Design System — règles durables

## Menus, filtres, playlists et réglages — 25 décembre 2026

- Un seul petit menu dans l'application : `ui/Menu.svelte` et ses lignes `ui/MenuItem.svelte`.
  Il vit dans la couche supérieure du navigateur : rien ne le coupe, il passe au-dessus du bouton
  s'il manque de place dessous. Sous 760 px, c'est une feuille en bas de l'écran, à portée du pouce,
  qui se ferme en la tirant. Flèches, Début, Fin, Échap et télécommande fonctionnent partout.
  Un appui à côté ferme le menu, sans activer ce qui se trouve dessous.
  Ne pas écrire un autre menu déroulant : `panel` accueille un petit formulaire (filtres, création).
- « Ajouter à une playlist » est partout le même panneau (`music/PlaylistPicker.svelte`) : un appui
  ajoute, un second retire, la création se fait sur place.
- Affiches : un appui long ouvre le menu sur un écran tactile, où le survol n'existe pas.
- Fiches : une action n'est offerte qu'une fois. L'édition est dans ⋯ ; les épisodes ne gardent que
  Lire, Vu et ⋯. La vignette d'un épisode le lance.
- Filtres : appliqués dès qu'ils changent, dans un panneau et non au-dessus de la grille ; chacun se
  retire d'une croix. Le genre est demandé au serveur : il porte sur tout le catalogue, pas sur la page.
- Playlists : grille de pochettes comme Musique, puis la playlist en pleine page, avec sa propre adresse.
- Paramètres : `ui/SettingGroup.svelte` et `ui/SettingRow.svelte`, le réglage à gauche et son contrôle
  à droite ; une case à cocher y est un interrupteur. Tout s'enregistre au changement, sans bouton.
  Ce qui demande plus d'un geste (mot de passe, double authentification) se déplie sous sa ligne
  (`editor`) ; le mot de passe n'est demandé qu'au moment d'une modification. Les réglages du serveur
  qui agissent ensemble gardent un seul bouton Enregistrer.
- Fenêtres : titre à gauche, croix à droite, action principale en encre inversée à droite. Une action
  qui jette du travail (« Revenir aux métadonnées du scan ») reste à part. Sous 640 px, plein écran.
- Fonction indisponible : dire ce qui manque et y mener, jamais un formulaire grisé.

## Parcours vus comme un utilisateur — 22 décembre 2026

- Fiches : le synopsis est dans l'en-tête (« de quoi ça parle ? » avant tout), trois lignes
  au plus s'il est long, texte entier dans Détails. Sur téléphone il suit les actions.
- Série sans lecture en cours : le bouton principal lance le premier épisode non vu
  (`startTarget`) ; l'icône de lecture est réservée aux boutons qui lancent vraiment un média.
- Épisodes : « Intro & générique » est dans le menu ⋯, pas sur une ligne à part.
- Une information qui ne dit rien est masquée : « Page 1 » seule, motif de recommandation
  identique au titre de la rangée, onglets de playlists vides.
- La navigation et la page portent le même nom : Playlists. L'autorisation de partage se règle
  uniquement dans l'administration.
- Premier démarrage : le dossier proposé suit le type choisi, le mot de passe est comptable
  et peut être affiché. `/app/admin/` mène au tableau de bord.
- Les langues sont écrites dans leur propre langue (Français, English).
- Adresse inconnue : `404.html` (repli de l'adaptateur, servi par le Core avec le statut 404)
  affiche `+error.svelte`. Titre supprimé ou non partagé : message propre, sans « Réessayer ».
- Bouton principal : encre inversée (`--btn`) partout, administration comprise ; l'accent marque
  un état, jamais une action.
- Pluriels : `{count#un|plusieurs}` dans les dictionnaires, jamais « (s) ».
- Administration : le titre de la page ou l'onglet suffit, la section ne le répète pas à l'écran.
  Le diagnostic mémoire est replié sous les sauvegardes.

## Bibliothèques préconfigurées — 5 novembre 2026

L'éditeur regroupe quatre rubriques : Général, Sources et dossiers, Réglages et
Accès. Réglages présente uniquement la langue des métadonnées, le suivi des
dossiers et les aperçus de la barre de lecture. Les paramètres détaillés sont
repliés dans Personnaliser les réglages : métadonnées/images, analyse, fournisseurs,
collections/intros, qualité des aperçus et sous-titres manuels. Les préférences
sans moteur (écriture dans les médias, sous-titres automatiques, fournisseurs
d'articles similaires) ne sont plus proposées comme réglages utilisables.

Les nouvelles bibliothèques reçoivent le profil défini dans `docs/LIBRARY_OPTIONS.md`.
Le bouton Appliquer les réglages recommandés permet d'adopter ce profil sur une
bibliothèque existante ; les langues, restrictions de fournisseurs et choix de
sous-titres sont conservés. Le formulaire doit être enregistré pour appliquer
le changement. Les valeurs explicites existantes ne sont pas réinitialisées à
l'ouverture. La validation ouvre les groupes repliés contenant un champ invalide.

Trickplay et langue/pays des métadonnées ont chacun une configuration dans la
bibliothèque. Les contrôles globaux correspondants sont retirés. L'ancien lien
`#trickplay-section` rejoint Bibliothèques, également depuis la recherche admin.
Les clés des fournisseurs restent dans Extensions et les préférences personnelles
d'affiches dans les paramètres du compte.

Vérification Chrome avec APIs simulées : dix parcours couvrant clair/sombre à
390/820/1440 px, création films/séries/musique, conservation du formulaire,
clavier, validation dans les groupes repliés, erreurs/reprise et format paysage.
Les liens historiques et les vues initiales simplifiées ont aussi été vérifiés.
Ces essais ne prouvent ni le NAS ni un fournisseur externe réel.

## Menus déroulants — 5 novembre 2026

Les champs `select` simples utilisent le sélecteur personnalisable natif lorsque
le navigateur prend en charge `appearance: base-select`. Le menu ouvert reprend
les fonds, bordures, rayons, typographie et états Halo, avec une coche de sélection,
des options de 44 px minimum et une hauteur défilante bornée. Le navigateur garde
la gestion du clavier, du focus et de la validation. Les listes multiples restent
des listes natives ; les navigateurs sans cette capacité gardent le contrôle
existant. Référence : [sélecteurs personnalisables](https://developer.chrome.com/blog/a-customizable-select).

Vérifié dans Chrome local, sur APIs simulées : clair/sombre à 390, 820 et 1440 px,
ouverture, choix au clavier et fermeture avec Échap, sans débordement horizontal.
Les autres moteurs et les appareils physiques ne sont pas vérifiés ici.

> Ce document est la source de référence pour les règles UX/UI partagées :
> tokens, thèmes, responsive, images, navigation et accessibilité. Les sections
> datées ci-dessous résument des décisions intégrées ; leurs rapports détaillés
> sont historiques et ne constituent pas une feuille de route.

## Administration et paramètres personnels — 5 novembre 2026

Le tableau de bord utilise toute la largeur disponible, avec des marges adaptatives,
sans plafond à 1 440 px. Les Clés API sont dans Système. La rubrique Extensions
regroupe la gestion des extensions et les raccourcis épinglés de Demandes et
Signalements. L’épinglage se fait depuis la fiche de l’extension, sous son bouton Paramètres ;
il est conservé par compte dans ce navigateur, sans synchronisation serveur.
Les raccourcis des extensions désactivées sont masqués. Acquisition et imports
reste un onglet de Demandes dans l’administration.

Le menu du profil donne accès aux paramètres personnels et au tableau de bord.
Demandes, Signalements et Mes statistiques sont dans le groupe Moi des paramètres ;
les deux premiers liens dépendent des extensions actives. Le lien « Demandes et
imports » est retiré du menu du profil. Le raccourci Demandes est également retiré
de la barre de navigation principale, à droite de Playlists ; son accès personnel
reste disponible dans les paramètres, groupe Moi.

Dans Apparence et accueil, le sélecteur de couleur d’accent est retiré. Les thèmes,
la taille des affiches, leur espacement et l’ordre des sections restent réglables.
Les recommandations sont activées en l’absence de préférence enregistrée et se
placent immédiatement sous Pour ce soir. Une désactivation explicite est conservée ;
si Pour ce soir est masqué, les recommandations suivent les autres sections visibles.

Vérifications locales : Svelte, lint, tests ciblés navigation/épinglage, build Web,
Chrome avec APIs synthétiques à 2 560 px et 390 px, accès paramètres personnels et
persistance d’une épingle après rechargement. Les changements UI ne sont pas déployés.
La réparation du stockage des sauvegardes sur le NAS et ses limites sont décrites
dans [ADMIN_BACKUPS.md](ADMIN_BACKUPS.md).

## Direction et périmètre

La direction historique améthyste est remplacée par Cinéma OLED (sombre) et
Pierre Douce (clair). Référence artistique : règles détaillées de la demande
utilisateur ; aucune image de maquette jointe à cette intervention.
Le logo officiel `static/images/brand-mark.svg` est conservé sans modification.

L’interface privilégie les images réelles du catalogue, une navigation horizontale,
un hero contenu et des rangées sans panneaux explicatifs vides. Aucun média,
image de test ou métadonnée fictive n’est ajouté au produit.

## Source visuelle unique

`apps/web/src/lib/styles/halo.css` porte les jetons Halo (dont les rayons
`--r-xs/sm/md/lg/xl` 8/12/16/22/28 px et pill) ; `tokens.css` les expose sous les
noms sémantiques (`--radius-*`, couleurs, états, ombres, polices, espacements).
Tous les coins arrondis sont des **squircles** : `corner-shape: squircle` global
dans `tokens.css` (repli sur l'arc circulaire si le moteur ne le gère pas, les
spinners `[class*='spinner']` restent ronds). Même règle dans la coquille desktop
(`apps/desktop/assets/shell.html`) et TV (`apps/tv/shell/shell.css`) ; Android
utilise `SquircleShape`, iOS `RoundedRectangle(style: .continuous)`. À rayon égal un
squircle paraît presque deux fois moins arrondi : les jetons sont multipliés par `--sq`
(1,75) quand `corner-shape` est géré, et `SquircleShape` applique le même facteur. Un rayon
écrit en pixels échappe à ce facteur : toujours passer par un jeton. Ne pas
réintroduire `RoundedCornerShape` ni désactiver `corner-shape`.
Fond sombre #09090B, surfaces #121215/#1E1E24 ; fond clair #EFECE6,
surfaces #FAF9F6/#E5E0D8. Le corail marque la sélection, l’ambre la lecture sombre.
Le bouton clair utilise #C2410C avec texte blanc pour préserver le contraste ;
#EA580C reste la teinte de marque. Pas de dégradé ambre/corail sur les actions.
Les interactions usuelles durent 150–220 ms et respectent reduced-motion.

Clair/Sombre/Système restent synchronisés avec les préférences du compte.
`static/theme-init.js`, chargé dans le head avant le rendu, applique le miroir
local de la préférence puis le système. La préférence authentifiée reste
prioritaire après hydratation ; CSP script-src self, aucun script inline ajouté.

## Compositions

- Header 72 px, recherche et profil, bibliothèques accessibles défilables si
  nécessaire ; logo inchangé. Administration séparée avec navigation latérale.
- Hero avec vrai backdrop lorsque disponible, sans agrandir une affiche portrait
  en faux backdrop ; rayon 24 px, hauteur desktop 350–480 px, mobile 360 px.
- Films/séries : affiches 2:3, rayon 12 px, largeur de rangée 160–190 px,
  deux affiches et amorce de la suivante sur mobile. Synopsis sur la fiche.
- Épisodes et reprise : 16:9, reprise illustrée avec l’artwork connu du catalogue,
  repli neutre si absent. Aucune section de reprise affichée sans historique.
- Musique : albums par défaut, en grille de pochettes carrées ; artistes en ronds,
  illustrés par une pochette, faute de portrait dans l’API. Dans une liste, toute la ligne lance le
  titre ; artiste et album y sont des liens. Le lecteur persiste dans le layout,
  sauf dans l’administration ; sa pochette ouvre le plein écran (paroles, file).
- Playlists : formulaires et listes existants, mêmes surfaces et rayons.
- Paramètres/administration : composants existants harmonisés, logique conservée.
  Les tableaux restent fonctionnels ; aucun hero cinéma dans l’administration.

## Composants accessibles

Évaluation du 23 octobre : [Bits UI](https://bits-ui.com/docs/introduction)
fournit des primitives sans style, avec gestion clavier/focus ;
[shadcn-svelte](https://shadcn-svelte.com/docs/components) propose des composants
à adapter. Décision : garder les composants natifs existants pour cette refonte,
sans migration générale ni nouvelle dépendance. Bits UI pourra être retenu pour
un futur composant complexe démontrant un besoin. Les flèches des rangées sont
accessibles au clavier et leur disponibilité est recalculée au redimensionnement.

## Vérifications et limites

Script reproductible : `node scripts/browser-cinema-ui.cjs`, contre le build Web
servi localement sur le port 5181 (Vite preview). Captures et mesures dans
`target/cinema-ui/`. Chrome headless ; clair/sombre ; 390/768/1440/1920 px.
Le script intercepte les APIs et les images avec des fixtures de test explicites.
Cette preuve porte sur la vraie interface Svelte, pas sur un serveur NAS ou sur
la disponibilité des artworks d’une bibliothèque personnelle.

Contrôles Web : `npm run check`, `npm run lint`, `npm test`, `npm run build`
depuis `apps/web`. Aucun changement de backend ou de format média.
Les essais navigateur/PWA physiques, Safari, Android/iOS, écoute humaine et
validation sur les médias personnels restent à effectuer. Les fiches musicales
indépendantes et images d’album/artiste ne sont pas des APIs existantes : aucune
prise en charge complète de ces fonctions n’est revendiquée ici.

Résultat final : 64 états de page dans le rapport, 74 captures (albums/artistes
et paysage inclus), sans erreur JavaScript ni débordement global détecté.
Les captures desktop/mobile, catalogue/fiche série, musique et administration
ont été inspectées visuellement. Les changements Clair/Sombre/Système, les
regroupements musicaux et le changement de saison sans navigation passent.
Références sélectionnées : `docs/evidence/2026-10-23/cinema-ui/`.
Contraste calculé des CTA lecture : 8,14:1 sombre, 5,18:1 clair ; ce calcul ne
constitue pas un audit WCAG complet de tous les états et composants.

## Jalon UX du 28 octobre 2026 — navigation et découverte

Le shell utilise désormais une navigation mobile/tablette nommée jusqu’à 900 px
(Accueil, Bibliothèques, Recherche, Playlists). Les bibliothèques personnalisées
restent accessibles dans un dialogue natif défilant ; Téléchargements est accessible
dans ce dialogue et directement dans le header desktop. Le lecteur musical se
place au-dessus de cette navigation sur petit écran. La route hors ligne garde son
indépendance de la session réseau.

L’accueil privilégie reprise puis ajouts récents films/séries. Les rangées au hasard,
classiques, formats courts et genres répétant le même sous-ensemble sont retirées
de l’accueil ; ces œuvres restent dans le catalogue. Une sélection fondée sur les
notes réellement présentes peut suivre. Le hero est stable dans la page chargée,
avec vrai backdrop, logo ou titre et deux actions. Cartes simplifiées : affiche 2:3,
titre, année/note disponible, progression et états utiles. Replis d’images neutres.
Les règles de langue, variantes manuelles et rotation restent dans selectArtwork.

Audit, décisions, protocole navigateur, limites et prochains jalons :
[Refonte UX 2026-10-28](https://github.com/maelmoreau21/Aether/blob/98dc878/docs/archive/ux/UX_REDESIGN_2026_10_28.md).
Ce jalon ne constitue pas la refonte complète des fiches ou de l’administration.

## Jalon fiches du 29 octobre 2026

Les fiches film/série utilisent `DetailHero.svelte` : logo ou titre unique,
backdrop réel seulement, poster 2:3 desktop et composition adaptée au téléphone.
Le backdrop couvre tout le bandeau, qui occupe le premier écran : identité, synopsis
et actions calés en bas à gauche, fiche rapide (notes, qualité, langues) en bas à droite.
La lecture précède les commandes secondaires ; les versions et l’inventaire
technique sont repliables. Les résumés longs sont extensibles, les images cassées
reviennent au texte ou à une surface neutre.

Un seul select de saison pilote les épisodes. Les lignes desktop et cartes
mobile gardent les vignettes 16:9, une lecture visible et les commandes avancées
repliables. Pagination et callbacks existants conservés. Méthode, preuves et
limites : [Fiches UX 2026-10-29](https://github.com/maelmoreau21/Aether/blob/98dc878/docs/archive/ux/UX_DETAILS_2026_10_29.md).

## Jalon administration du 29 octobre 2026

`AdminShell.svelte` porte le cadre et une liste unique de rubriques. Sidebar
persistante à partir de 1100 px ; dialogue natif en dessous, avec fermeture fixe
et liste défilante. Fragments existants et liens de tâches conservés. Une seule
navigation est rendue à la fois ; focus et défilement sont rétablis après sélection.

La vue d’ensemble affiche d’abord serveur, Nodes, lecteurs et indexations, sur
deux colonnes sur téléphone. Les erreurs de diagnostic restent visibles et les
informations techniques secondaires restent disponibles. Méthode et limites :
[Administration UX 2026-10-29](https://github.com/maelmoreau21/Aether/blob/98dc878/docs/archive/ux/UX_ADMIN_2026_10_29.md).

## Jalon bibliothèques du 29 octobre 2026

L’éditeur distingue six tâches : Général, Sources et dossiers, Métadonnées et
images, Indexation, Accès et Avancé. Rail desktop, sélecteur mobile/tablette et
paysage bas, contenu défilant et actions fixes. Les groupes techniques sont
repliables ; la validation révèle le champ invalide avant de lui donner le focus.
Un dossier doit être explicitement ajouté avant enregistrement. Réglages et
contrats conservés ; détails et limites : [Bibliothèques UX](https://github.com/maelmoreau21/Aether/blob/98dc878/docs/archive/ux/UX_LIBRARIES_2026_10_29.md).

## Jalon tâches du 29 octobre 2026

La file d’opérations précède les planifications et l’automatisation, désormais
repliables. Filtres par état limités explicitement à la page chargée ; type,
bibliothèque, état et actions avant les détails techniques. Les erreurs d’action
survivent aux actualisations automatiques. Aucun état d’arrêt ou de reprise
n’est inventé ; garde du lease et contrats conservés. Preuves et limites :
[Tâches UX](https://github.com/maelmoreau21/Aether/blob/98dc878/docs/archive/ux/UX_TASKS_2026_10_29.md).

## Jalon musique du 29 octobre 2026

> Remplacé par la refonte du 17 décembre 2026 : [Playlists et musique](PLAYLISTS_AND_MUSIC.md).

Albums/artistes puis groupe sélectionné, sans répéter toute la liste des titres.
Pochettes carrées, initiales d’artistes faute de portrait, replis d’images neutres.
La portée des regroupements par page est explicite. Lecture principale visible,
file/playlist/format en actions secondaires. Barre mobile compacte au-dessus de
la navigation, file et paroles dans un dialogue natif avec transport fixe et
options de lecture. État/contrats conservés ; [preuves et limites musique](https://github.com/maelmoreau21/Aether/blob/98dc878/docs/archive/ux/UX_MUSIC_2026_10_29.md).


## Profil et composition des fiches — 5 novembre 2026

Dans Demandes, le bouton Rechercher reste cliquable avant saisie : la validation
native du champ explique les recherches vides ou trop courtes (2 caractères).
Le curseur d'attente apparaît seulement pendant une recherche effective ; un
survol ne lance aucune requête. Le Core reste responsable de la recherche ARR.

Les fiches film/série conservent l'image entière sur un fond flouté dès que le
cadrage couperait plus de 8 % de sa surface. Les logos gardent leurs proportions
et la largeur du titre suit l'espace disponible. L'illustration transparente
supplémentaire n'est affichée qu'en l'absence de fond de scène, pour éviter de
superposer deux compositions. Les logos ont une ombre de contraste.

Les variantes de fonds sans langue sont préférées lorsqu'elles existent. Pour
les logos, la langue de l'interface puis une variante neutre sont retenues ; si
les seules variantes connues sont dans une autre langue, le titre texte localisé
remplace le logo. Les choix manuels restent prioritaires. Sans métadonnées de
langue ou sans autre image disponible, aucun texte incrusté dans les pixels
n'est détecté ou traduit automatiquement.

Validation : `scripts/browser-profile-artwork-fixes.cjs` teste le parcours de
recherche, l'absence d'import GitHub et des images larges, carrées et verticales
à 390/1920 px dans Chrome avec APIs synthétiques. Ce contrôle local ne valide
pas les fournisseurs ARR ou les images d'un serveur déployé.
