# Notes de version de Mira

## v2.1.2

### Mira

- **Nouveauté** Les mods de Silver Palace se règlent en jeu avec des commutateurs, des curseurs et des raccourcis. Une caméra libre, des animations MMD et des options d’image sont aussi disponibles. Le composant SPF intégré se charge tout seul lorsqu’un mod activé en a besoin.
- **Nouveauté** Silver Palace prend en charge la DualSense et la DualSense Edge sans pilote de manette virtuelle et affiche les icônes PlayStation lorsqu’une manette est connectée.
- **Nouveauté** L’overlay d’Endfield peut lire des animations MMD, désactiver certains mods pour la session et comparer les performances avec et sans mods.
- **Nouveauté** Les réglages d’Endfield couvrent le style à l’encre, les tissus, les chiffres de dégâts et la langue de chaque personnage. Les animations, boutons et curseurs des mods peuvent aussi recevoir un raccourci.
- **Nouveauté** Wuthering Waves propose une caméra libre, des animations MMD et une vérification de la compatibilité des mods avec la version actuelle du jeu. Le HDR est disponible avec DirectX 12.
- **Nouveauté** Arknights peut agrandir les textures par IA, remplacer les voix, enregistrer des préréglages par élément, alterner les mods et les échanger avec AMR.
- **Amélioration** Arknights crée ses paquets directement depuis la bibliothèque de mods. Les changements sont plus rapides et les textures occupent moins de mémoire vidéo.
- **Amélioration** Redimensionner la fenêtre d’Arknights ne change que la taille de l’image. La résolution de rendu reste la même.
- **Amélioration** Les importateurs utilisant une version corrigée sont mis à jour vers celle intégrée à Mira avant le lancement du jeu.

### Composants intégrés

<details>
<summary>EFMR · 1.1.0.304 → 1.1.0.437</summary>

- **Nouveauté** Ajout des animations, caméras et musiques MMD, avec plusieurs danseurs à la fois.
- **Nouveauté** Prise en charge de davantage de contenus EFF et BEM, dont les matériaux, les sons, les vidéos et les effets.
- **Amélioration** Réduction de la charge du processeur et de la mémoire vidéo dans les scènes à plusieurs personnages.

</details>

<details>
<summary>XXMI · 1.4.6.25 → 1.4.6.90</summary>

- **Nouveauté** Ajout des pistes d’animation, des sons, des vidéos, d’une caméra libre et des animations MMD.
- **Amélioration** Les mods peuvent suivre un modèle dont le hash a changé après une mise à jour du jeu. Les rechargements sont plus rapides et utilisent moins de mémoire.

</details>

<details>
<summary>WWMI DX12 · 2026.12.2.19 → 2026.12.3.46</summary>

- **Nouveauté** Ajout d’une caméra libre, des animations MMD, des sons et des vidéos.
- **Amélioration** Les mods se chargent plus vite et utilisent moins de mémoire.

</details>

<details>
<summary>XXMI Vulkan · 4.5.0.93 → 4.5.0.99</summary>

- **Correctif** Meilleure détection des modèles et des niveaux de détail. Les valeurs écrites par les menus sont désormais bien enregistrées.

</details>

<details>
<summary>EFF · 2.0.44.16 → 2.0.47.16</summary>

- **Nouveauté** Possibilité de verrouiller les modèles détaillés LOD0 et de masquer certains calques de l’interface du jeu.

</details>

<details>
<summary>Outils Arknights · 1e82eb6f → 1.0.0.93</summary>

- **Nouveauté** Ajout de l’agrandissement des textures par IA et du remplacement des voix sur PC.
- **Amélioration** Les illustrations remplacées s’affichent en entier au lieu d’être rognées comme l’original.

</details>

## v2.1.1

### Mira

- **Nouveauté** Choisissez Steam Input ou XInput direct pour chaque jeu. Dans Silver Palace, vous pouvez aussi utiliser une DualSense ou une DualSense Edge comme manette Xbox.
- **Amélioration** Configurez le suivi du temps de jeu Steam pour plusieurs jeux à la fois. Avec Spacewar, le temps de jeu simultané ne compte qu’une fois. Si Steam n’a pas les droits requis, le suivi reste actif sans l’overlay en jeu.
- **Correctif** Le décompte Steam s’arrête désormais même si un processus de Silver Palace se bloque à la fermeture.
- **Correctif** Wuthering Waves reconnaît la nouvelle structure de WWMI DX12 et ne signale plus à tort l’absence de dxil.dll lors de la mise à jour ou de l’activation.
- **Correctif** Arknights vérifie à nouveau les mods ignorés et réutilise les paquets installés conformes au manifeste de mise à jour.

### Composants intégrés

<details>
<summary>EFF · 2.0.40.16 → 2.0.44.16</summary>

- **Correctif** Correction des noms de personnages et des remplacements de matériaux. Les raccourcis des mods ne s’appliquent que lorsque le personnage concerné est visible.

</details>

<details>
<summary>WWMI DX12 · 2026.12.1.18 → 2026.12.2.19</summary>

- **Amélioration** Mise à jour des correspondances de textures et correction de l’affichage lorsque plusieurs ressources utilisent des parties distinctes d’un même tampon.

</details>

<details>
<summary>XXMI Vulkan · 4.3.0.93 → 4.5.0.93</summary>

- **Amélioration** Amélioration de la détection des shaders et correction des déformations du squelette et des poids de mélange entre deux rendus successifs.

</details>

<details>
<summary>APMI · 0.5.0 → 0.6.0</summary>

- **Amélioration** Les scripts d’Azur Promilia indiquent désormais la version 0.6.0 aux mods.

</details>

<details>
<summary>Outils Arknights · f9213543 → 1e82eb6f</summary>

- **Correctif** Si le jeu utilise un format de squelette différent, la conversion conserve l’encodage Spine du mod pour éviter un échec au lancement.

</details>

## v2.1.0

### Mira

- **Amélioration** Cliquez sur « Redémarrer maintenant » pour installer la mise à jour en arrière-plan et rouvrir Mira automatiquement.
- **Nouveauté** Après une mise à jour, consultez les changements depuis votre version précédente et dépliez chaque composant pour en savoir plus.
- **Correctif** Le bouton « Voir » de la notification ouvre directement la page « À propos et mises à jour ».

## v2.0.5

### Mira

- **Nouveauté** Suivez le temps de jeu Steam par titre et utilisez l’interface Steam même en lançant le jeu directement.
- **Amélioration** À l’importation, Mira identifie le chargeur adapté aux mods d’Endfield d’après leur contenu.
- **Amélioration** Le bouton de lancement indique si le jeu est en cours et demande confirmation avant de forcer sa fermeture.
- **Nouveauté** Activez la prise en charge de la DualSense Edge et du Steam Controller dans les paramètres d’Endfield.
- **Nouveauté** Ouvrez les annonces et les offres non lues de la boutique depuis le panneau en jeu de Wuthering Waves.
- **Amélioration** La liste et la recherche d’Arknights privilégient les opérateurs les plus utilisés et ceux qui ont le plus de mods.

### Composants intégrés

<details>
<summary>EFMR · 1.1.0.296 → 1.1.0.304</summary>

- **Amélioration** Les personnages gardent plus de détails et les saccades diminuent au chargement et lors des changements de tenue.
- **Nouveauté** La DualSense Edge et le Steam Controller sont pris en charge, y compris les pavés tactiles.

</details>

<details>
<summary>Outils Arknights · dbad0bda → f9213543</summary>

- **Amélioration** Prévisualisez les animations Spine 4.3 et reconstruisez uniquement les paquets concernés après une mise à jour du jeu.
- **Correctif** Les anciennes tenues ne se chargent plus pendant le téléchargement de la nouvelle version du paquet.

</details>

## v2.0.4

### Mira

- **Nouveauté** Gérez les modèles Better Endfield Next (BEM) pour Endfield dans Mira.
- **Nouveauté** Changez de tenue, contrôlez les animations des mods et activez les journaux EFMR depuis le panneau en jeu.
- **Amélioration** Associez davantage de jeux à Steam et synchronisez les jeux installés même hors connexion.
- **Amélioration** Prévisualisez les illustrations d’Arknights à la demande et importez des mods depuis des paquets de ressources.
- **Correctif** La barre des tâches de Windows ne masque plus le menu de la zone de notification.

### Composants intégrés

<details>
<summary>EFMR · 1.1.0.289 → 1.1.0.296</summary>

- **Nouveauté** Contrôlez les animations des mods, la journalisation et la collecte des diagnostics en temps réel.
- **Amélioration** Les textures identiques partagent la mémoire vidéo et les menus sont plus fluides, y compris à la manette.

</details>

<details>
<summary>EFF · 2.0.39.14 → 2.0.40.16</summary>

- **Amélioration** Un panneau de diagnostic aide à identifier les saccades, désormais moins fréquentes en combat.

</details>

<details>
<summary>WWMI DX12 · 2026.12.1.12 → 2026.12.1.18</summary>

- **Correctif** Les masques de certains matériaux, les textures et le rendu après rechargement ont été corrigés.

</details>

<details>
<summary>XXMI Vulkan · 4.3.0.88 → 4.3.0.93</summary>

- **Correctif** L’affichage des interfaces superposées et la fermeture du jeu sont plus stables.

</details>

<details>
<summary>Outils Arknights · dca94bd9 → dbad0bda</summary>

- **Amélioration** L’importation par lots et la vérification des textures consomment moins de mémoire et affichent la progression par paquet.

</details>
