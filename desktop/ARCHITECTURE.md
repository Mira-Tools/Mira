# Mira desktop

The manager is a Rust application. The desktop crates ship together. Node.js is used for component builds, packaging and maintenance tools.

## Crates

| Crate | Holds |
| --- | --- |
| `qaqr-core` | Games, Mods, loaders, downloads, settings. No GPUI. Synchronous. |
| `qaqr-ui` | Design tokens, glass, controls, images, dialogs. See `DESIGN.md`. |
| `qaqr-ui-*` | One area of pages each: library, arknights, downloads, settings, overlay, … |
| `qaqr-site-browser` | The WebView2 window for signing in to GameBanana, started with `--helper site-browser`. |
| `qaqr` | Windows, navigation, tray, helper modes, start and exit. |
| `steam-bridge` | Steam library settings, backup and restore, game tracking and launch tasks. |

Steam and Task Scheduler keep per-game copies of `steam-bridge.exe` in the existing `%LOCALAPPDATA%\EndfieldSteamBridge` layout. The installed manager ships the Rust helper at `resources/app/resources/steam-bridge/steam-bridge.exe`. Build the helper with `cargo build -p steam-bridge` when trying Steam settings from a development build.

Steam settings use the games configured in Mira. On opening the page the helper reads Steam's local catalogue and compares full names, localized titles and executable filenames. Only one exact title match can be preselected. An executable-only match or an ambiguous name needs a selection. For built-in games without a local match, Mira checks the public store using the game definition. Names of custom games stay local unless the player chooses to search the store. The player may also paste a store link or AppID.

The confirmation lists the AppIDs and any game paths that will be filled in. An existing binding keeps its AppID until restored. When a newly supported game already has a Steam installation, its original manifest and game directory stay with Steam. The four original games keep their earlier locations and launcher-specific rules. New games using the standard launch paths need no entry in that compatibility list.

For a direct launch Mira prepares the Mods and the loader as usual. If Steam is running as administrator under the configured account, its copy of the bridge starts the prepared game or loader so the Steam overlay can reach the game at creation. Only a short-lived process ticket goes to disk. The launch arguments go through a one-use local pipe between the two verified copies of the bridge. After sending them Mira never retries the start, even if the acknowledgement is lost. A companion that only waits for a game stays outside this handoff.

When Steam lacks elevation, Mira starts the game itself and the bridge follows the matching client for play time only. A library click without a ticket wakes an independent Mira through the scheduled task and returns. The optional mode that counts Mira's time still lets Steam start a fresh manager and track its whole process tree.

## Controllers and Steam time

The Steam page stores `steamRecordTime` on each game. An absent value keeps the existing behaviour of dedicated bindings and leaves other games off. A Steam Input session counts automatically. Direct XInput launches stay outside the Steam overlay to avoid a second controller. With timing enabled the bridge follows the real game client. Opening a publisher's launcher alone does not start a session.

An existing binding always wins, including when the account, installation or launch options need attention. Other games can share Valve's [Spacewar example](https://partner.steamgames.com/doc/sdk/api/example) (480). Steam installs it. With Steam closed, the player can enable or restore one launch option per account. Mira saves the original option, leaves the installation and manifest with Steam, and keeps arguments off disk. A manual library click without a ticket still starts the example.

Start each shared game in Mira. The first request opens a Spacewar session and later games join the same session, including while Steam is opening it. Each launch uses its own pipe and follows its own client. The session ends after the last game exits. Steam uses one layout and counts overlapping time once.

Silver Palace can leave its client stalled during shutdown and its publisher's launcher in the tray. Steam continues tracking both after the bridge exits. For a shared Steam Input launch the bridge returns the new process ID and creation time on the private pipe. Mira's sender acknowledges launch immediately and stays outside Steam's tree. It follows the matching client, bootstrap and newly started launcher. After the client exits it allows four seconds for a restart. If the publisher's launcher reappears, the sender asks its window to close and checks for a restart again two seconds later. It then retires that launcher's process, including a tray copy, and its recorded hidden helpers. A pre-existing launcher stays open.

A stalled client needs all of the following evidence before cleanup. Its window was present and is now gone, its own CEF shutdown record and the network shutdown record are fresh and close together, and CPU and file activity have stopped for 20 seconds. Both logs are checked at the start and end of that interval. CEF may append hundreds of KiB of statistics after shutdown, so the bridge scans from the beginning for the client's record. Timing-only sessions use the same evidence to stop counting without closing processes.

The batch button previews the games with working clients before saving. It keeps installed bindings, sends only new unambiguous library matches to the installer, and enables shared timing for the remaining clients. An existing damaged binding requires individual review. The shared launch option is set up once per Steam account and reused. Timing changes leave controller choices alone.

The game controller page stores `steamController` and `steamInput`. Only Silver Palace accepts `dualSenseXInput` and `dualSenseEdgeXInput`. When Endfield uses EFMR the common controls are locked and the EFMR controller page edits `efmr-options.ini`. The two sets of choices stay independent. The native runtime owns input in that case, including the original DualSense Edge fix.

For [Steam Input gamepad emulation](https://partner.steamgames.com/doc/features/steam_controller/steam_input_gamepad_emulation_bestpractices), Steam starts the prepared loader. For common direct input, `--helper controllers` follows the chosen game after a successful start. It reads the new Steam Controller over USB or Puck and the selected Sony models over USB or Bluetooth. A live pad gets an Xbox 360 target through the installed ViGEmBus driver. Losing foreground releases the targets, stops rumble and lets the Steam Controller restore its desktop bindings. The helper can outlive Mira and exits with the game.

`vendor/` has GPUI itself with a backdrop blur and a hook for Direct3D painting; see `vendor/README.md`.

## Core

Pages call the typed functions in `api/`. General services live in `support/`.

- **Blocking.** Functions read, write and wait on the calling thread. A view runs them with `task::attempt(|| ...).await`, which also turns a panic into an error; `task::run` is for work that cannot fail. No async in core.
- **Types.** Every request and answer is a struct with named fields, `#[derive(Clone, Debug, Serialize, Deserialize)]` and `#[serde(rename_all = "camelCase")]`, so existing files keep their field names. Never hand `serde_json::Value` to a page. A file other software or the old manager also reads keeps its exact format, and fields we do not know survive.
- **Errors.** `Result<T>` instead of `{ success: false, error }`. The message is for the user, from `t!`. `coded(code, message)` when the caller must tell cases apart, `task::CancelToken` and `is_canceled` for work the user stopped.
- **Events.** `webContents.send` became a `pub static NAME: Topic<T>` beside the code that emits it; `api` re-exports it.
- **State.** Shared state lives in a `static` with a `Mutex` or `RwLock`, and a sequence that must not interleave holds a lock for its whole length. Never hold a lock while asking the user, waiting for the network or emitting an event.
- **Configuration.** `config::read` and `config::update`. Never write the file any other way.
- **Operation log.** An `api` call that can fail goes through `operation_log::run(channel, input, || ..)`: changes are always recorded, reading calls only when they fail. `observe` also keeps the identifying fields of the result, `choose` is for dialogs. Never pass a password or key as input.
- **Dialogs.** Use `support::dialogs`.
- **Texts.** `t!("same.key", name = value)`. The base translations live in `locales/base`. New desktop keys live in `locales/zh-CN/desktop.json`. The settings pages and overlay override existing keys by their full paths in `locales/zh-CN/settings.json`.
- **Processes.** Start them through `system::launch`; no console window may flash.
- **Paths.** `paths::*`, and `comparable`, `same`, `is_inside` to compare. File names are not always valid UTF-8 in archives, but Windows paths are kept as `PathBuf`; a path stored in JSON is text.
- `native/character-index` and the desktop helpers (key helper, tray host) are part of this program now: the index is a module, the helper is the same executable started with `--helper <name>`. The scripts `press_*.ps1`, `press_*.py` are not used any more. Loaders and tools that run by themselves (`ArknightsTools.exe`, `EFMRLoader.exe`, `texconv.exe`, `UnRAR.exe`, `7za.exe`, the MEGA worker, the Steam bridge) stay separate programs, called as before.

## Development

1. Use idiomatic Rust with enums for string states, iterators, `Option`, early returns with `?`, small modules. No `unwrap` on anything that can fail at run time.
2. Same cost or better. A step that reads only what changed must still read only what changed. Large directory walks list each folder once; hashing and decoding use several threads.
3. `todo!()` marks what is not written yet. Nothing with `todo!()` is finished.
4. Test formats, matching, migration and ordering where the rules are easy to misread. A few good tests per module are enough.
5. Tests and trial runs never touch real data: set `QAQR_USER_DATA` and `QAQR_DATA_DIR` to temporary folders. `D:\Mira`, `%APPDATA%\QAQ-Revival` and game folders are read-only. Never start or stop the installed manager or a game.
6. Comments state facts a reader needs and cannot see. No history, no "ported from" remarks, no names of people.

## The program

`crates/app` holds what is not a page. `main.rs` lets a helper process do its work and end, `start.rs` decides whether this process is the manager (one per profile, under its random name) and reads the configuration, `services.rs` starts and stops what runs beside the window, `window.rs` keeps the main window (place, closing, tray, zoom, the in-game window), `native.rs` talks to Windows about it, and `shell/` draws the rail, the bar and the stage with the pages.

- **An area that needs a call at start or exit** gets a `step` in `services.rs`. What the first list of games depends on belongs into `prepare`, before the window; everything else into `start`, on a worker.
- **Calls into Windows about our own window** go through `natively` in `window.rs`: Windows answers them with messages before they return, and GPUI cannot take those while the app is borrowed.
- **Trying a page:** `QAQR_OPEN` names it: `library[/<character>[/<Mod>]]`, `library/@<kind:id>`, `downloads[/<source>[/<item>]]`, `presets`, `gacha`, `game[/<section>]`, `settings[/<section>]`. While the driver runs (`GPUI_KIT_DRIVER`) there is no tray icon, no global hotkey and no in-game window, and the launch button starts nothing: made-up profiles name the real games of the PC. Leave other buttons that start or change a game alone.
- **The installed program** is built with the feature `installed`, which only makes it ask for administrator rights. Files dropped on such a window come through `WM_DROPFILES`, because Explorer may not use OLE with it, and become the same events in GPUI.

## Trying the program without touching the screen

A build with `--features driver` obeys commands on standard input when `GPUI_KIT_DRIVER=stdin` is set: `click 38 200`, `scroll 700 500 0 -160`, `type 文字`, `key escape`, `wait 500`, `screenshot out.png`. On Windows the window is visible and takes the real mouse, so start the program on a desktop of its own (`CreateDesktop`, `STARTUPINFO.lpDesktop`). The commands are listed in `website/docs/driver.md` of gpui-kit.

## Loaders a PC cannot run

`LoaderService::unsupported` says why, and everything asks it: `LoaderInfo::unsupported` brings the words to the launch menu, the Mods and the import, `set_enabled` refuses with them, and `leave_unsupported` puts another primary loader in place at the start of the manager and before a game starts. EFMR gives a reason when DXGI lists graphics cards and none is from NVIDIA. An empty list, as in some remote sessions, is no reason. The log names the cards at each start.

## Better Endfield Next (BEM) on Windows

BEM is an optional Endfield companion. Its saved loader ID is `be`. Its launch switch defaults to off. Selecting another installation turns it off again. The Windows setup wizard comes from the [upstream releases](https://github.com/Dr-hydra/Better-Endfield/releases) with the SHA-256 digest published by GitHub. The manager can also use an existing Next installation. It never installs an XInput proxy.

Mira keeps imported BEM packages under `data/BetterEndfield/Mods` using the usual library layout and disabled folder prefix. On an enabled start, it writes the active package paths to `%LOCALAPPDATA%/BetterEndfieldNext/catalog/custom-model/runtime.ini` under the same mutex as the model overlay. Other entries and outfit selections stay with Better Endfield Next. Duplicate package IDs and overlapping Windows resources cannot be active together. The game reads the packages from their original locations in Mira.

With EFMR or EFMI enabled, the existing launcher loads the Better Endfield Next Host from its installation. With the primary loader off, Better Endfield Next starts the game and EFF can wait for it. An existing `xinput1_4.dll` blocks this integration because it can load another Host independently of the switch.

## Arknights resources

The code is in `core/games/arknights`. `plan.rs` reads the enabled Mods: every file with what it replaces, and a digest per bundle of names, sizes and times. The tools get that list and read the files of the library themselves. A Mod that cannot be read stands in `Plan::refused`; the tools list the ones they cannot use. `problems.rs` joins both with what imports left open. None of them keeps the others from being built.

`service/building.rs` builds the library before a start, in place, and only what changed. Beside the build, `enabled-bundles.json` records what each bundle was made of. While the game runs, `reload.rs` compares that record, and what patches changed since, with the plan. The difference becomes one patch in a folder named by its content, so a state that was there before needs no work. More than 100 bundles wait for the next start.

`service/switching.rs` renames folders in one go and tells the pages at once. `service/live.rs` collects the requests that come while a patch is made and hands them over together. When the game does not take it, the folders go back and the pages are told again. `service/variants.rs` makes the patches for the other versions of an open part ahead.

`enhance.rs` is the only owner of the graphics card. It enlarges what the user looks at first, then the pages of the Mods in use, and pauses while a game runs. Builds never wait for it. Finished pages are taken in by a build of their own while no game runs; a switch stops that build, a start waits for its end.

Only what is in use is enlarged: the version of a part that is switched on, or the game's own where there is none and the user wants those too. Another choice of mode has a library build list all pages. After any other change `reload::look` compares the digests of the plan with those of the last build and has the tools make only the bundles that differ. They are kept for the next build, and their pages go first. What is finished is never searched for on the disk: the tools note it in `Textures/index.tsv`, which the manager reads for the size in use and, after a restart, for how far the list has come.

An enlarged page is stored in two sizes, but the engine reads the whole chain of mip levels of any texture with more than one, whatever `m_MipCount` says. `textures.bytes_read` in the tools is that length, and every build checks for it. A shorter texture at the end of a bundle's stream file stays empty in the game, with `async texture load: failed to load` in its `Player.log`.

The game with its Mods is previewed from a merged bundle. It and what is unpacked of it lie beside each other in the folder of the result (`bundle`, `items`), since the tools refuse to write into a folder that holds what they read.

`runtime.rs` talks to the runtime in the game over its pipe. `preview_worker.rs` keeps the tools running, one process each for previews, the game's originals, imports and comparisons, patches, and the enlarger.

`service/real_tools.rs` is an ignored test that runs the service with the real tools on the installed game, which is only read.

## The Arknights library

A version is a folder, and its name is what everything else about it is kept under. `settings_migration.rs` follows renames in the database, presets, rotation pools, keys and the history.

- `service/switching.rs` is the only place that switches. `sets.rs` gives the pages one call for a mixed set of versions to use and to release, and `history.rs` records what each call changed: the last 20 steps with the way back, and what was in use on the first switch of each of 14 days.
- `facts.rs` reads what is known about all versions at once (tags, notes, times, sizes, import) for the list of versions. `view/versions.rs` filters and orders it. The search knows `-word` and `标签:`, `作者:`, `来源:`, `备注:`, `导入:`, `是:`.
- `import_log.rs` gives every import an id, which its versions keep. Packages that are imported together share one while an `import_log::begin` scope is held.
- `storage.rs` measures the derived folders. The database is only compacted when the user asks for it.
- `covers.rs` keeps drawn covers as WebP and converts older ones in small steps while no game runs.
- `identity.rs` names versions for other devices: by the SHA-1 of the bundle they came from and the exchange key of the part. `preset_exchange.rs`, `transfer/` and `export.rs` use the same names, and AMR knows them too.
- `transfer/` speaks to AMR on a phone in the local network, only while its page is open. The code of the phone travels in a header, never in an address.
- `export.rs` writes archives for the computer (`pack.json`, loose files with their bindings) or for the phone (the original bundles). `pack.rs` reads the first kind. Names and paths of such a list are not trusted.
- `live_edit.rs` follows a folder with an exported part. The first save becomes a version, later ones update it and go to the running game.
- `rotation.rs` turns the versions of a part, `hotkeys.rs` binds keys to presets, the next version and the next turn.

## SPF of Silver Palace

`api/spf.rs` is all of SPF for the pages. Settings are SPF's own files in `data/SPF`: `spf.ini`, and `view.ini`, `motion.ini`, `media.ini`, `inspect.ini`, `world.ini`, `voice.ini`, `squad.ini` and `stage.ini` for its features. `games/pak/spf/settings.rs` has one table of the entries. They can be changed with and without the game, a file gets only what was set, and comments and unknown entries stay. After a change a running game is asked to read the files again (`settings` on the control pipe) and what it says about them is shown. SPF refuses a whole feature file for one wrong line, so nothing it would refuse is written. SPF speaks English on the pipe; `games/pak/spf/said.rs` has the words of this program for its sentences about movements and settings. The errors of a manifest stay as they are, they are for its author.

The looks are the weather, the voices, the squad, outfits and guests on a stage (`games/pak/spf/looks.rs`). They change the running game, so the first of them that is switched on asks the player once (`ui/src/looks.rs`), and `spfLooksAccepted` of the game keeps the answer. Each has a switch of its own, and SPF comes along with the next start while one of them is on. A field the game leaves out of its answer is not known and nothing fails for it. `LOOKS_SINCE` is the first SPF that has them. An older one refuses all of `motion.ini` for `cast`, which is therefore only offered with a stage. `[wear]` of `stage.ini` has an entry for each character that shows another outfit. Keys change these files too while the game runs, so their pages read them again with every look at it. Only the running game knows its characters, outfits and voice languages. `roster.rs` keeps them in `data/SilverPalace/spf-roster.json` and gives them the names and pictures of the library.

`state.ini` holds what players chose in Mods. SPF writes it from memory, so the manager edits it only while the game is closed and otherwise asks through the pipe. The table of all keys (`keys.rs`) comes from the running game, or from the manifests of the enabled Mods with `state.ini` on top.

`api/spf_mods.rs` is what concerns a single Mod. What a player chose in one (`choices.rs`) goes by the entries of `state.ini`, so it survives renaming and updates. Presets, the looks of a character (`spf-outfits.json`) and the backups before a reset all keep it in that form. A running game gets it through the pipe, control by control, and a Mod that is not in the game yet gets it before the next start from `data/SilverPalace/choices-next.json`.

The packages of a Mod are read when the game starts and stay until it ends. The in-game window therefore never renames folders to pause Mods while the game runs: it pauses what the manifests do through the pipe and says what stays. Who is on screen comes from the pipe as well (`overlay/spf_activity.rs`), asked once a second while the window shows and skipped when something else uses the pipe. Everything that says a change comes with the next start offers a restart (`ui-library/src/restart.rs`), which closes the game as its X does, waits until its Mods are out and starts it again.

The free camera shares its rules (`endfield/native_camera.rs`, `CameraProfile`) and its page (`ui-settings/src/camera`, `CameraHost`) with EFMR. An SPF without `features` in its `status` is from before all this: the pages work and say that an update is needed.

## EFMR while the game runs

`api/efmr.rs` has what goes beyond the older settings of `api/endfield.rs`. What asks the game all the time answers with `Heard`: EFMR names no features, so a command it refuses as unknown is `Old`, and a page says so instead of failing. `games/endfield/efmr_live.rs` has the commands, and the in-game window asks them only while their page is open (`ui-overlay/src/efmr`).

Leaving a Mod or a part of the interface out of a run is the game's own memory and ends with it. Nothing is renamed or written, unlike the switches of the library. A Mod that others need something of goes together with them, after a question. A comparison with and without Mods needs the game in front, so the in-game window hides for it (`overlay/mod_comparison.rs`).

Each newer feature has a small file of its own beside the runtime: `efmr-motion.ini`, `efmr-binds.ini`, `efmr-voices.ini`, `efmr-cloth.ini`, `efmr-login.ini` and `efmr-dash.ini`. EFMR drops a whole file for one line it cannot read. The manager therefore names that line and leaves the file alone until it is put right, and writes nothing EFMR would refuse. Entries it does not know stay. The version of the installed runtime decides what is offered (`SINCE`), and the running game takes changes over on a reload. Settings of performances reach it without one, and what plays goes on; an EFMR from before 1.1.0.435 reads them with its scripts. Names of characters in the game's files have their own table in `efmr_names.rs`; one that is missing there shows as it is.

What is set by character stands on one page (`ui-settings/src/endfield/efmr/characters`): languages and packs of voices, who stands at the login, and who keeps dashing. All of it and the layout of phones came with one version, `PLAY` in `runtime_version.rs`. While the page shows, a running game tells which lines of a pack it knows, which movements there are for the login and who can keep dashing. Packs of voices are `.bevoice` files in `Voices` beside the runtime. `efmr_voice_packs.rs` reads nothing of them but `manifest.json`, and the section `[packs]` of `efmr-voices.ini` has their order and switches. A pack that is dropped on the window or given to the import of Mods goes there (`ui-extras/src/voice_packs.rs`), whatever the current game is.

Works of MikuMikuDance are read by `games/mmd.rs` for SPF and EFMR, and `ui-overlay/src/works.rs` is the player and the list of both.

## The engine of the importers

The importers run our build of 3DMigoto, and Wuthering Waves on Direct3D 12 the same engine inside the `wwmi-dx12` add-on. `games/engine` is all that build has beyond the original: `Engine` is where it is for a game (folder, backend, program, and the add-on's own file), `support.rs` tells by the files a build names what it can do, and `api/engine.rs` has it for the pages. The documents of the formats are in `qaqr/docs` of `native/xxmi-runtime`.

Settings are files beside `d3dx.ini`, one table in `settings.rs`: `mira-display.ini`, `mira-stage.ini`, `mira-video.ini`, `mira-media.ini`, `mira-match.ini`, `mira-options.ini` and `mira-game.ini`. The rules are those of SPF's files, whose parser (`games/ini_file.rs`) they share: only what was set is written, comments and unknown entries stay, and nothing the engine would refuse. A comment behind a value is part of it here, but for `mira-game.ini`, where a blank and a `;` begin one. A setting the add-on had before is the same field and goes to `wwmi_dx12.ini` while Direct3D 12 is on, which the add-on reads only when the game starts. After a change a running game gets what the channel has a command for (movements, the field of view), otherwise `settings` with the names of the files that changed, which leaves the scripts alone, and a `reload` where the scripts depend on it or the build has no such command.

`\\.\pipe\XXMI.Control.<pid>` speaks EFMR's protocol, so `endfield/control_pipe.rs` serves it with a `Spec` of its own. `features` of its `status` says what the running build has. The controls page of the in-game window, hiding all Mods and the reload after a switch use it in every game with an importer; without the channel they go on with keys as before.

- The camera (`mira-camera.ini`) is a `CameraProfile` like those of EFMR and SPF, and its page is the same one. A build from before it took the keys, the mouse and the gamepad from the game refuses the file for an entry of that kind, so a change with such a build takes them out.
- Movements are works in `MMD/<work>`. The engine goes strictly by `set.ini` or the names of the files, so `works.rs` reads them by its rules instead of those of `games/mmd.rs`, and imports them. `faces.rs` has the numbers of expressions a player found. Newer builds guess them; what the player says about a guess goes into the same `faces.ini`, since the channel takes no Japanese names. Where the stage and the dancers stand is in `mira-stage.ini` too: the running game is asked with `motion place` and writes it down itself while something plays, otherwise `settings.rs` does. The panel for it, `ui/src/placing.rs`, is the one of EFMR.
- Who stands beside the player's character for a dance (`[guests]` of `mira-game.ini`) is on the page of the movements, not on that of the game's look, whose switch it needs. Only the running game knows who can come, so the list is asked for and not kept; a place keeps the name the game gave.
- `matches.rs` puts what the engine says about scripts together by Mod. The record of new hashes, `mira-remap.txt`, is held by the running engine, which writes it back: a build with `matches_forget` clears it on request, and with an older one it is only removed while the game is closed.
- Keys of the engine, of the camera and of the player (`mira-binds.ini`) stand on the importer's page of keys, where `loader_hotkeys.rs` compares all of them. Those of the player name a script by its path, which follows when a Mod or its item moves (`characters/item_moves.rs`). A Mod that is switched off keeps the path it has otherwise.

- `mira-game.ini` is how Wuthering Waves itself looks: effects of the picture, weather, effects, its interface and the language of the voices. The engine reads and changes objects of the game for it, so all of it is behind one switch, which asks once. `games/engine/game.rs` has what the running game says: how far the engine got with the objects and what came of each setting. A part that is not in `features` of `game status` is not in the build, and sections of the file that are not known here are left alone. So is `[closeup]`, which does what `no_fade` of the camera does without the objects and is only for those who write the file.
- `packs.rs` has a running game take over Mods that were switched in a list without loading its scripts again. The name of the folder stays the record, and the engine is told after the rename. What it has not loaded, what was changed while it was off, and what others need falls back to a reload, or waits for the player's where nothing is reloaded by itself. The engine remembers what it was told through a load of the scripts. So whatever was switched in this run is compared after each load, and one that is back in the library is switched on again.
- What the engine, each Mod and each script cost (`perf`) has the form of EFMR's answer, and `ui-extras/src/performance.rs` draws both. The engine measures only while it is asked. Names of Mods are for the page alone: no log and no diagnostic file gets them from there.

A page offers only what the build for the next start can do (`Support`). Entries of a strict file that the build is too old for are listed among its problems with a button that takes them out. An older one, a missing one and an unknown game folder each have a page of their own instead, `Engine::instead`, and the keys a build does not listen to are not listed.

`run_log.rs` keeps a record of the last twenty runs for a report of a fault, `data/Diagnostics/engine-runs.jsonl`, since the logs of the engine are off. While a game runs it asks the channel for numbers: a full look half a minute after the player is in the world and every five minutes then, and a small one each minute that is only written when the game ends. Names of Mods, files, characters and keys are not even read from the answers. A busy channel is left alone. The diagnostic package takes the file along.

A repaired build in use goes along with the one at hand before a start, as EFMR does: the runtime and the Core of the importers (`xxmi::follow_forks`), `wwmi-dx12` (`follow_fork`) and its HDR. The update on the page does the same when no release is newer than the build that came with the manager. `ownership.json` of `wwmi-dx12` records whose build the files are, because an older one has a digest no package knows any more. Records from before tell it by the number: the fork counts on behind the author's.

HDR of Wuthering Waves (`wuwa/dx12/hdr.rs`) is a RenoDX add-on beside `wwmi-dx12`, off at first. One file goes into the game's folder, and only the one the manager put there is replaced or removed. It tells in `ReShade.ini` whether it knows the shaders of this version of the game.

## EFMR preview resources

The 3D preview and cover generator read the selected scripts, their declared defaults and the manager's matching bridge declarations. They do not run the Mod or read the player's active outfit. The Direct3D renderer shades the preview and resolves its depth edges before either display or readback.

Some scripts draw native parts using only an index buffer hash and count. An installation can supply local references in `resources/preview3d/efmr/`. This directory is separate from loader data and is excluded from the portable package. Its optional `index.json` is an array of sets. The first set for which every entry in `requires` matches a texture override applies to the first model at LOD 0.

```json
[{
  "requires": ["1234abcd-300", "abcd1234-96"],
  "parts": {"1234abcd-300": "Face (local reference)"},
  "shadows": ["abcd1234-96"]
}]
```

Each key pairs a lowercase eight-digit IB hash with its decimal index count. Its folder can supply `index.ib` (u32 triangles), `position.buf` (three f32 values, Z up), `uv.buf` (two f32 values), a colour map (`diffuse.dds`, `diffuse.png`, `face.dds`, `iris.dds` or `hair.dds`) and optionally `normal.dds`. Only native draws take a replacement mesh. Re-exported components can take a missing colour map. The optional `shadows` list suppresses untextured hair and eyelid shadow geometry that would otherwise draw opaque. Use part names that identify approximate geometry. Keep local references out of source control and releases.

## Arknights previews

`core/src/games/arknights/preview` answers what a source holds and where the files of an item are. A Mod that is made of whole models and pictures is read where it lies, without the tools (`loose.rs`). Bundles, the game itself and Mods with only some pages of a model go through the resident `ArknightsTools --serve`, which hands over skeletons, atlases and textures as they are stored.

`view/spine` reads `.skel` and JSON skeletons of Spine 3.8 and atlases, poses them as the game's runtime does, and mixes animations. Files of Mods are not to be trusted: a reader checks every count against what is left of the file, and whatever it accepts can be posed and drawn. `raster.rs` draws without a graphics card, for lists, covers and exports.

On the screen a canvas (`ui/src/gpu/sprites.rs`) draws pictures and models alike. A model that plays has a `Motion`: the window presents the same scene with every frame of the display and the canvas asks for its next moment, without any view being drawn. Only the time below a model is drawn again, 25 times a second. Textures (`gpu/textures.rs`) are read and copied to the card on workers, are shared by all previews and keep to one budget of up to 512 MB. Nothing of them stays in the program's memory.

Pictures are shown plain at once. How the game shows them enlarged is looked up afterwards in the texture store (`preview/enlarged.rs`), whose BC7 textures go to the card as they are. What is missing is ordered from the enlarging service, one preview at a time.

## Packaging and installing

`Mira.exe` is the main program in `Mira-<version>-win-x64-portable.rar`. `QAQ-Revival.exe` forwards existing shortcuts to it. The separate `QAQ-Revival-<version>-win-x64-portable.rar` carries the same manager under the old filename alone because earlier updaters reject `Mira.exe` at the root. Both packages retain the manifest identifiers, profiles and data paths. Clients that reject the GitHub repository redirect need one manual extraction of the Mira archive into the existing installation with the manager closed.

`tools/package.ps1` (PowerShell 7) builds the release program and lays out the portable folder with the loader packages, the licences and the manifest the updater checks. `-Assets` defaults to the current checkout. Run `npm ci` at its root for the locked dependencies. Helpers are built under `build/helpers` and loader packages under `local-components`. `tools/deploy.ps1` replaces the program files of an installation by such a folder and moves the old ones to a backup; data, downloads and `resources\fix` stay. `--data <folder>` runs any copy of the program on the data of another installation.
