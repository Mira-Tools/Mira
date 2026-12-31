//! SPF, which gives the Pak Mods of Silver Palace switches, sliders and keys in the game.
//!
//! It is a module of Aurora's, which copies it into the game for one run. Its settings and the library stay outside:
//! a file in the game's folder tells it where they are, and goes with the Mods when the run ends
//! (`native/spf/docs/control-pipe.md`).

pub mod control;
pub mod manifest;

use std::fs;

use super::aurora;
use crate::{
    games::{
        controllers::{self, ForSpf},
        definitions::SILVER_PALACE,
        importer_launch::set_ini_value,
        settings,
    },
    install::{
        component_packages::{Component, active_package, component_package},
        component_updates::PackageUpdates,
        xxmi::{COMPONENTS_CHANGED, ComponentSource, ComponentsChanged},
    },
    json_store,
    prelude::*,
    system::files,
};

pub(super) const STATUS_FILE: &str = "runtime-status.json";
pub(super) const MODULE: &str = "SPF.asi";
/// Answers the game with the controller that `controllers` reads (`native/spf/docs/gamepad.md`).
const GAMEPAD: &str = "xinput1_4.dll";
const SETTINGS: &str = "spf.ini";
/// What Aurora calls the game.
const AURORA: &str = "sp";
const MODE: &str = "spfMode";

/// Its settings, saved states and log.
pub(crate) fn root() -> PathBuf {
    paths::data_root().join("SPF")
}

/// When SPF goes into the game.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpfMode {
    /// When an enabled Mod is made for it, or a controller is read for the game.
    #[default]
    Auto,
    Always,
    Off,
}

impl SpfMode {
    const fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Always => "always",
            Self::Off => "off",
        }
    }
}

/// A switch of SPF's own that is on unless its settings say otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SpfOption {
    HideUid,
    /// Characters do not fade when the camera comes close.
    KeepClose,
}

impl SpfOption {
    const fn key(self) -> &'static str {
        match self {
            Self::HideUid => "hide_uid",
            Self::KeepClose => "disable_camera_fade",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpfOptions {
    pub hide_uid: bool,
    pub keep_close: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SpfStatus {
    pub mode: SpfMode,
    /// An enabled Mod is made for it.
    pub needed: bool,
    /// A controller goes through it.
    pub controller: bool,
    pub version: Option<String>,
    /// The short source commit.
    pub build: Option<String>,
    /// Why there is no package to load.
    pub error: Option<String>,
    pub updates: PackageUpdates,
    /// It is in the running game.
    pub running: bool,
    /// Nothing before its first run, which writes them.
    pub options: Option<SpfOptions>,
    pub folder: PathBuf,
}

pub fn mode() -> SpfMode {
    let saved = settings::game(SILVER_PALACE).map(|game| game.text(MODE)).unwrap_or_default();
    serde_json::from_value(saved.into()).unwrap_or_default()
}

pub fn set_mode(mode: SpfMode) -> Result<()> {
    settings::update_game(SILVER_PALACE, |game| game.set(MODE, mode.name())).map(drop)
}

fn option(text: &str, option: SpfOption) -> bool {
    let mut own = false;
    let value = text.lines().map(str::trim).filter_map(|line| {
        if line.starts_with('[') {
            own = line.to_ascii_lowercase().starts_with("[runtime]");
        }
        let (key, value) = line.split_once('=').filter(|_| own)?;
        key.trim().eq_ignore_ascii_case(option.key()).then(|| value.split(';').next().unwrap_or_default().trim().to_ascii_lowercase())
    });
    !matches!(value.last().as_deref(), Some("false" | "0" | "no" | "off"))
}

/// A running game takes it over by itself.
pub fn set_option(which: SpfOption, on: bool) -> Result<()> {
    let file = root().join(SETTINGS);
    let text = fs::read(&file).with_context(|| t!("desktop.spf.options.firstRun"))?;
    let changed = set_ini_value(&text, "Runtime", which.key(), if on { "true" } else { "false" });
    json_store::write_text(&file, &String::from_utf8_lossy(&changed))
}

pub(super) fn status(mods: &[PathBuf]) -> SpfStatus {
    let package = active_package(Component::Spf);
    let version = package.as_ref().ok().and_then(|(bundle, _)| bundle.manifest.version.clone());
    let options = fs::read(root().join(SETTINGS)).ok().map(|bytes| {
        let text = String::from_utf8_lossy(&bytes);
        SpfOptions { hide_uid: option(&text, SpfOption::HideUid), keep_close: option(&text, SpfOption::KeepClose) }
    });
    SpfStatus {
        mode: mode(),
        needed: mods.iter().any(|folder| manifest::is_used_by(folder)),
        controller: controllers::for_spf().is_some(),
        updates: component_package(Component::Spf).state(version.as_deref()),
        build: package.as_ref().ok().map(|(bundle, _)| bundle.manifest.build()),
        error: package.err().map(|error| error.to_string()),
        running: control::SPEC.game_process(&root()).is_some(),
        version,
        options,
        folder: root(),
    }
}

/// Asks for a newer build. False when that failed, which the status explains.
pub fn check_updates(force: bool) -> Result<bool> {
    let package = component_package(Component::Spf);
    package.check(force);
    Ok(package.state(None).error.is_none())
}

/// The versions when a newer build is known.
pub(crate) fn update_versions() -> Option<(Option<String>, Option<String>)> {
    let held = active_package(Component::Spf).ok().and_then(|(bundle, _)| bundle.manifest.version);
    let updates = component_package(Component::Spf).state(held.as_deref());
    updates.update_available.then_some((held, updates.latest))
}

/// Downloads the newer build for the next start. The game holds a copy of its own, so it may run.
pub fn update() -> Result<String> {
    let _operation = aurora::OPERATION.begin().with_context(|| t!("backend.pak.busy"))?;
    let held = active_package(Component::Spf).ok().and_then(|(bundle, _)| bundle.manifest.version);
    let installed = component_package(Component::Spf).update(held.as_deref())?;
    COMPONENTS_CHANGED.emit(ComponentsChanged { game_id: SILVER_PALACE.into(), source: Some(ComponentSource::Spf) });
    settings::notify_games_changed();
    Ok(installed.version)
}

/// Where SPF looks for its settings and Mods outside the game.
fn link(aurora_mods: &Path) -> PathBuf {
    aurora_mods.join("_SPF").join("manager.txt")
}

/// `options` are lines with `=`, which SPF reads once.
fn write_link(aurora_mods: &Path, data: &Path, mods: &[PathBuf], options: Vec<String>) -> Result<()> {
    let mods = mods.iter().filter(|folder| manifest::is_used_by(folder)).map(PathBuf::as_path);
    let lines = std::iter::once(data).chain(mods).map(|path| path.to_string_lossy().into_owned());
    let lines = std::iter::once("spf-manager 1".to_owned()).chain(lines).chain(options);
    let text: String = lines.map(|line| line + "\n").collect();
    let file = link(aurora_mods);
    fs::create_dir_all(file.parent().unwrap_or(aurora_mods))?;
    json_store::write_text(&file, &text)
}

fn remove_link(aurora_mods: &Path, data: &Path) {
    let file = link(aurora_mods);
    let _ = fs::remove_file(&file);
    // What the player's own SPF keeps there stays.
    if let Some(folder) = file.parent() {
        files::remove_directory_if_empty(folder);
    }
    let _ = fs::remove_file(data.join(STATUS_FILE));
}

fn options(aurora_mods: &Path) -> Vec<String> {
    let text = fs::read_to_string(link(aurora_mods)).unwrap_or_default();
    text.lines().skip(2).filter(|line| is_option(line)).map(str::to_owned).collect()
}

fn is_option(line: &str) -> bool {
    [GAMEPAD_LINE, ICONS_LINE].iter().any(|option| line.starts_with(option))
}

const GAMEPAD_LINE: &str = "gamepad=";
const ICONS_LINE: &str = "icons=playstation";

/// The game gets a copy, so that the package can change while it runs.
fn controller_options(module: &Path, wanted: ForSpf) -> Result<Vec<String>> {
    let copy = root().join(GAMEPAD);
    let bytes = fs::read(module)?;
    if fs::read(&copy).ok().as_ref() != Some(&bytes) {
        fs::write(&copy, bytes).with_context(|| copy.display().to_string())?;
    }
    let mut lines = vec![format!("{GAMEPAD_LINE}{}", copy.display())];
    if wanted.icons {
        lines.push(ICONS_LINE.into());
    }
    Ok(lines)
}

/// Whether controllers can go to the game through SPF.
pub(in crate::games) fn takes_controllers() -> bool {
    mode() != SpfMode::Off && active_package(Component::Spf).is_ok_and(|(bundle, _)| bundle.files.contains_key(GAMEPAD))
}

/// Whether SPF takes the controller in the run of this folder.
pub(super) fn has_controller(aurora_mods: &Path) -> bool {
    options(aurora_mods).iter().any(|line| line.starts_with(GAMEPAD_LINE))
}

/// Has Aurora take SPF along for this start when it is wanted. The answer is what to tell the user when it cannot.
pub(super) fn attach(aurora_mods: &Path, mods: &[PathBuf]) -> Option<String> {
    detach(aurora_mods);
    let controller = controllers::for_spf();
    let wanted = match mode() {
        SpfMode::Auto => controller.is_some() || mods.iter().any(|folder| manifest::is_used_by(folder)),
        SpfMode::Always => true,
        SpfMode::Off => false,
    };
    if !wanted {
        return None;
    }
    let load = || {
        let (bundle, _) = active_package(Component::Spf)?;
        let module = bundle.files.get(MODULE).context(MODULE)?;
        fs::create_dir_all(root())?;
        let gamepad = controller.zip(bundle.files.get(GAMEPAD));
        // The driver stands in for it, so the Mods still get their switches.
        let options = gamepad.map_or(Ok(vec![]), |(wanted, module)| controller_options(module, wanted));
        let options = options.unwrap_or_else(|error| {
            warn!("[SPF] No controller in this run: {error:#}");
            vec![]
        });
        write_link(aurora_mods, &root(), mods, options)?;
        aurora::set_module(AURORA, MODULE, Some(module))
    };
    let error = load().err()?;
    warn!("[SPF] Not in this run: {error:#}");
    detach(aurora_mods);
    Some(t!("desktop.spf.notLoaded", reason = error))
}

/// Nothing of SPF stays in the game or in Aurora's settings.
pub(super) fn detach(aurora_mods: &Path) {
    remove_link(aurora_mods, &root());
    if let Err(error) = aurora::set_module(AURORA, MODULE, None) {
        warn!("[SPF] Still in the list of Aurora: {error:#}");
    }
}

/// Tells a run that has SPF where its Mods are now. False for one without.
pub(super) fn relink(aurora_mods: &Path, mods: &[PathBuf]) -> Result<bool> {
    let is_linked = link(aurora_mods).is_file();
    if is_linked {
        write_link(aurora_mods, &root(), mods, options(aurora_mods))?;
    }
    Ok(is_linked)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        games::test_files::{list, write},
        install::{component_packages::downloads_folder, mi_forks::sha256},
        support::testing,
    };

    #[test]
    fn the_game_only_holds_a_pointer_that_leaves_with_the_run() {
        let folder = tempfile::tempdir().unwrap();
        let (game, data) = (folder.path().join(r"Paks\AuroraMods"), folder.path().join(r"data\SPF"));
        write(folder.path(), "lib/甲/Coat; #1/mod.ini", "[Mod]\nid=coat\n");
        write(folder.path(), "lib/甲/Plain/x_P.pak", "");
        write(folder.path(), "data/SPF/runtime-status.json", "{}");
        write(folder.path(), "Paks/AuroraMods/_SPF/own.txt", "");
        let mods = ["Coat; #1", "Plain"].map(|name| folder.path().join("lib/甲").join(name));
        write_link(&game, &data, &mods, vec![]).unwrap();
        let text = fs::read_to_string(link(&game)).unwrap();
        assert_eq!(text.lines().collect::<Vec<_>>(), ["spf-manager 1", &data.to_string_lossy(), &mods[0].to_string_lossy()]);
        remove_link(&game, &data);
        assert_eq!(list(&game), ["_SPF", "_SPF/own.txt"]);
        assert!(!data.join(STATUS_FILE).exists());
        fs::remove_file(game.join(r"_SPF\own.txt")).unwrap();
        write_link(&game, &data, &[], vec![]).unwrap();
        remove_link(&game, &data);
        assert!(list(&game).is_empty());
    }

    #[test]
    fn aurora_takes_spf_along_only_for_a_run_that_needs_it() {
        // The controllers of the game count, too.
        let _guard = testing::exclusive();
        let package = downloads_folder().join("spf").join("a".repeat(40));
        write(&package, "SPF.asi", "module");
        write(&package, GAMEPAD, "gamepad");
        let manifest = json!({ "source": "https://github.com/Mira-Tools/SPF", "sourceCommit": "a".repeat(40),
            "version": "999.0.0.1", "files": { "SPF.asi": sha256(b"module"), "xinput1_4.dll": sha256(b"gamepad") } });
        write(&package, "component.json", &manifest.to_string());
        let folder = tempfile::tempdir().unwrap();
        let game = folder.path().join("AuroraMods");
        write(folder.path(), "lib/Coat/mod.ini", "[Mod]\nid=coat\n");
        write(folder.path(), "lib/Plain/x_P.pak", "");
        let (coat, plain) = (folder.path().join("lib/Coat"), folder.path().join("lib/Plain"));
        let listed = || {
            let config: Value = json_store::read(&aurora::app_data().join(r"Aurora\UserData\config.json")).unwrap_or_default();
            config["games"]["sp"]["custom_addons"].as_array().cloned().unwrap_or_default()
        };

        assert_eq!((attach(&game, &[plain.clone()]), listed().len()), (None, 0));
        assert!(!relink(&game, &[]).unwrap() && !game.exists());

        assert_eq!(attach(&game, &[plain.clone(), coat.clone()]), None);
        assert_eq!(listed(), [json!(package.join("SPF.asi"))]);
        let text = fs::read_to_string(link(&game)).unwrap();
        assert_eq!(text.lines().skip(1).collect::<Vec<_>>(), [&root().to_string_lossy(), &coat.to_string_lossy()]);
        assert!(relink(&game, &[plain]).unwrap());
        assert_eq!(fs::read_to_string(link(&game)).unwrap().lines().count(), 2);

        detach(&game);
        assert!(listed().is_empty() && list(&game).is_empty());

        // A controller needs it without any Mod, and keeps it when the Mods change.
        let old = config::current();
        let with = |fields: Value| {
            let mut entry = json!({ "id": SILVER_PALACE });
            entry.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
            config::update(|config| {
                config.set("games", json!([entry]));
                Ok(())
            })
            .unwrap();
            assert_eq!(attach(&game, &[]), None);
            assert_eq!(relink(&game, &[coat.clone()]).unwrap(), listed().len() == 1);
            let lines = options(&game);
            detach(&game);
            lines
        };
        let gamepad = format!("gamepad={}", root().join(GAMEPAD).display());
        let on = with(json!({ "dualSenseEdgeXInput": true }));
        let plain_pictures = with(json!({ "dualSenseXInput": true, "playStationIcons": false }));
        let steam = with(json!({ "steamController": true, "steamInput": false }));
        let off = with(json!({ "dualSenseXInput": true, "spfMode": "off" }));
        config::update(|config| {
            *config = (*old).clone();
            Ok(())
        })
        .unwrap();
        assert_eq!(on, [gamepad.clone(), "icons=playstation".into()]);
        assert_eq!((plain_pictures, steam, off), (vec![gamepad.clone()], vec![gamepad], vec![]));
        assert_eq!(fs::read(root().join(GAMEPAD)).unwrap(), b"gamepad");
    }

    #[test]
    fn options_are_on_unless_the_settings_say_otherwise() {
        let text = "[UI]\nhide_uid=false\n[Runtime]\n; hide_uid=false\nhide_uid = true ; note\ndisable_camera_fade=False\n";
        assert_eq!((option(text, SpfOption::HideUid), option(text, SpfOption::KeepClose)), (true, false));
        assert!(option("", SpfOption::KeepClose));
        let changed = set_ini_value(text.as_bytes(), "Runtime", SpfOption::HideUid.key(), "false");
        assert!(!option(&String::from_utf8(changed).unwrap(), SpfOption::HideUid));
    }
}
