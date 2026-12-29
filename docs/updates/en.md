# Mira release notes

## v2.1.1

### Mira

- **New** Choose Steam Input or direct XInput per game. Silver Palace can also use a DualSense or DualSense Edge as an Xbox controller.
- **Improved** Set up Steam playtime tracking for several games at once. Games sharing Spacewar count overlapping time once. If Steam lacks the required privileges, playtime is still tracked without the in-game overlay.
- **Fixed** Steam playtime now stops when a Silver Palace process stalls during shutdown.
- **Fixed** Wuthering Waves now recognises the new WWMI DX12 layout and no longer reports a missing dxil.dll during updates or setup.
- **Fixed** Arknights rechecks previously skipped mods and reuses installed bundles that match the update manifest.

### Bundled components

<details>
<summary>EFF · 2.0.40.16 → 2.0.44.16</summary>

- **Fixed** Corrected character names and material overrides. Mod hotkeys now apply only when the corresponding character is on screen.

</details>

<details>
<summary>WWMI DX12 · 2026.12.1.18 → 2026.12.2.19</summary>

- **Improved** Updated texture matches and corrected rendering when several resources use different ranges of one buffer.

</details>

<details>
<summary>XXMI Vulkan · 4.3.0.93 → 4.5.0.93</summary>

- **Improved** Improved shader matching and fixed skinning and blend weights across consecutive draws.

</details>

<details>
<summary>APMI · 0.5.0 → 0.6.0</summary>

- **Improved** The Azur Promilia scripts now report version 0.6.0 to mods.

</details>

<details>
<summary>Arknights Tools · f9213543 → 1e82eb6f</summary>

- **Fixed** Preserved the mod’s Spine encoding when the game uses a different skeleton format, preventing launch failures after conversion.

</details>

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
