# Mira release notes

## v2.1.0

### Mira

- **Improved** Select “Restart now” to install the update in the background and reopen Mira automatically.
- **New** After an upgrade, see what changed since your last version and expand any bundled component for details.
- **Fixed** “View” in the update notification now opens About & Updates directly.

## v2.0.5

### Mira

- **New** Track Steam playtime per game and use the Steam overlay when launching games directly.
- **Improved** Mira detects the right loader for Endfield mods from their contents during import.
- **Improved** The launch button shows when a game is running and asks before forcing it to close.
- **New** Enable DualSense Edge and Steam Controller support in Endfield settings.
- **New** Open unread store entries and notices from the Wuthering Waves overlay.
- **Improved** The Arknights roster and search results prioritize frequently used operators and those with more mods.

### Bundled components

<details>
<summary>EFMR · 1.1.0.296 → 1.1.0.304</summary>

- **Improved** Characters retain more detail, with less stutter during initial loading and outfit changes.
- **New** Added DualSense Edge and Steam Controller support, including touchpad input.

</details>

<details>
<summary>Arknights Tools · dbad0bda → f9213543</summary>

- **Improved** Preview Spine 4.3 animations and rebuild only affected bundles after a game update.
- **Fixed** Older skin packs no longer load while the latest pack is still downloading.

</details>

## v2.0.4

### Mira

- **New** Manage Better Endfield Next (BEM) models for Endfield in Mira.
- **New** Switch outfits, control mod animations and toggle EFMR logging from the in-game overlay.
- **Improved** Link more games to Steam and sync installed games even when offline.
- **Improved** Preview Arknights illustrations on demand and import mods from bundles.
- **Fixed** The Windows taskbar no longer covers the tray menu.

### Bundled components

<details>
<summary>EFMR · 1.1.0.289 → 1.1.0.296</summary>

- **New** Control mod animations, logging and diagnostic capture in real time.
- **Improved** Identical textures now share video memory, with fewer stalls when opening menus or using a controller.

</details>

<details>
<summary>EFF · 2.0.39.14 → 2.0.40.16</summary>

- **Improved** A performance panel helps identify stutter, and combat runs more smoothly.

</details>

<details>
<summary>WWMI DX12 · 2026.12.1.12 → 2026.12.1.18</summary>

- **Fixed** Corrected material masks and fixed textures and rendering state after reloading.

</details>

<details>
<summary>XXMI Vulkan · 4.3.0.88 → 4.3.0.93</summary>

- **Fixed** Fixed instability when showing overlays or exiting the game.

</details>

<details>
<summary>Arknights Tools · dca94bd9 → dbad0bda</summary>

- **Improved** Batch imports and texture checks use less memory and show progress for each bundle.

</details>

## v2.0.3

### Mira

- **Improved** Mira prepares EFMR with default settings the first time you use Endfield.
- **Improved** When Aurora opens the official launcher, the game starts as soon as it’s ready.
- **Improved** Shorter, clearer hints distinguish application settings from game settings.

### Bundled components

<details>
<summary>EFMR · 1.1.0.286 → 1.1.0.289</summary>

- **Fixed** Controllers keep working in menus during outfit changes, and weapons retain detail after reattachment.

</details>

## v2.0.1

### Mira

- **New** Added Silver Palace and Azur Promilia, plus Aurora mod support for Neverness to Everness.
- **New** Configure upscaling, frame generation and DLSS 5 in Graphics Enhancement.
- **Improved** Mira starts faster and loads character lists and Arknights previews sooner.
- **Improved** Check and adapt affected Arknights mods in one go after a game update.

### Bundled components

<details>
<summary>EFMR · 1.1.0.277 → 1.1.0.286</summary>

- **Improved** Use a controller to drag items and adjust colors, with less rendering overhead in crowded scenes.

</details>

<details>
<summary>EFF · 2.0.37.14 → 2.0.39.14</summary>

- **New** Trigger 3D interactions in the open world with the keyboard or side mouse buttons.

</details>

<details>
<summary>WWMI DX12 · 2026.12.0.11 → 2026.12.1.12</summary>

- **Fixed** Fixed flickering mods, misplaced textures and frozen expressions on some characters.

</details>

<details>
<summary>XXMI Vulkan · 4.0.1.82 → 4.3.0.88</summary>

- **Fixed** Hidden models now respect mod toggles when ray tracing is on.

</details>

<details>
<summary>Arknights Tools · ad10ca31 → dca94bd9</summary>

- **Improved** Faster animation decoding and lossless image export, with lower memory use for large images.

</details>
