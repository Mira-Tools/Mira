# Mira release notes

## v2.1.3

### Mira

- **New** Silver Palace can hold the weather and time of day, switch the voice language, change how your team looks, call other characters to the stage and preview official outfits on your PC. These options are off by default, and only you see the changes.
- **New** Endfield can import voice packs, let short combat lines follow the voice language of a character, change the character on the title screen, use the phone layout and keep the special dash going. These options are off by default.
- **New** Wuthering Waves gains settings for its own picture, weather, effects, interface and voices. They are off by default.
- **New** MMD motions in Wuthering Waves support dances for two to four, with other characters on the stage.
- **New** You can see how much time each Wuthering Waves mod and script takes and compare the same scene with and without mods.
- **Improved** Switching Wuthering Waves mods in the list while the game runs usually no longer reloads every script.
- **Improved** Arknights uses AI to enlarge only the textures in use and handles what changed after you switch mods.
- **Improved** EFMR stays off on PCs without an NVIDIA graphics card, and Mira explains why.
- **Fixed** Some Arknights illustrations could stay empty with AI upscaling on. The affected bundles are rebuilt the first time you start the game after the update.
- **Fixed** Arknights game resources replaced by a mod could not be previewed.

### Bundled components

<details>
<summary>EFMR · 1.1.0.437 → 1.1.0.442</summary>

- **New** Added .bevoice voice packs, a choice of title screen character, the phone layout and a sustained special dash.

</details>

<details>
<summary>XXMI · 1.4.6.90 → 1.4.6.151</summary>

- **New** Added group dances, moving hair and skirts, and switching of single mods.
- **Improved** Mods reload faster and use less memory.

</details>

<details>
<summary>WWMI DX12 · 2026.12.3.46 → 2026.12.3.74</summary>

- **New** Added group dances and switching of single mods.
- **Improved** Identical textures are loaded only once, which lowers video memory use.

</details>

<details>
<summary>SPF · 1.0.6.11 → 1.0.6.13</summary>

- **New** Added weather, voices, team looks, previews of official outfits and characters on the stage.

</details>

<details>
<summary>Arknights tools · 1.0.0.93 → 1.0.0.96</summary>

- **Fixed** Fixed enlarged textures that stayed empty and a crash when closing the game after switching mods.

</details>

## v2.1.2

### Mira

- **New** Silver Palace mods can be adjusted in game with switches, sliders and hotkeys. A free camera, MMD motions and picture switches are included. The bundled SPF loads by itself when an enabled mod needs it.
- **New** Silver Palace works with DualSense and DualSense Edge without a virtual controller driver and shows PlayStation button icons while one is connected.
- **New** The Endfield overlay can play MMD motions, switch off individual mods for the session and compare performance with and without mods.
- **New** Endfield settings now cover the ink look, cloth, damage numbers and the voice language of single characters. You can also assign hotkeys to animations, buttons and sliders of mods.
- **New** Wuthering Waves gains a free camera, MMD motions and a check of whether mods still match the current game version. HDR is available on DirectX 12.
- **New** Arknights can enlarge textures with AI, replace voices, save presets for individual parts, rotate mods and exchange them with AMR.
- **Improved** Arknights builds its bundles straight from the mod library. Switching is faster and textures use less video memory.
- **Improved** Dragging the Arknights window scales the picture only. The rendering resolution stays the same.
- **Improved** Importers that use a repaired build are brought up to the one bundled with Mira before the game starts.

### Bundled components

<details>
<summary>EFMR · 1.1.0.304 → 1.1.0.437</summary>

- **New** Added MMD motions, camera work and music, with several dancers at once.
- **New** Added support for more EFF and BEM content, including materials, sounds, videos and effects.
- **Improved** Reduced CPU cost and video memory use in scenes with several characters.

</details>

<details>
<summary>XXMI · 1.4.6.25 → 1.4.6.90</summary>

- **New** Added animation tracks, sounds, videos, a free camera and MMD motions.
- **Improved** Mods can follow meshes whose hash changed in a game update. Reloads are faster and use less memory.

</details>

<details>
<summary>WWMI DX12 · 2026.12.2.19 → 2026.12.3.46</summary>

- **New** Added a free camera, MMD motions, sounds and videos.
- **Improved** Mods load faster and use less memory.

</details>

<details>
<summary>XXMI Vulkan · 4.5.0.93 → 4.5.0.99</summary>

- **Fixed** Improved mesh and LOD matching. Values written by menus are now saved correctly.

</details>

<details>
<summary>EFF · 2.0.44.16 → 2.0.47.16</summary>

- **New** Detailed LOD0 models can be locked and single layers of the game interface hidden.

</details>

<details>
<summary>Arknights Tools · 1e82eb6f → 1.0.0.93</summary>

- **New** Added AI enlargement of textures and voice replacement on PC.
- **Improved** Replaced artwork is shown whole instead of being cropped like the original.

</details>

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
