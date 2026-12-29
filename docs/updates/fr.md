# Notes de version de Mira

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

## v2.0.3

### Mira

- **Amélioration** Mira prépare EFMR avec les paramètres par défaut lors de la première utilisation d’Endfield.
- **Amélioration** Lorsque Aurora ouvre le lanceur officiel, le jeu démarre dès qu’il est prêt.
- **Amélioration** Des indications plus concises distinguent les paramètres de Mira de ceux des jeux.

### Composants intégrés

<details>
<summary>EFMR · 1.1.0.286 → 1.1.0.289</summary>

- **Correctif** La manette reste active dans les menus pendant un changement de tenue et les armes gardent leurs détails une fois rééquipées.

</details>
