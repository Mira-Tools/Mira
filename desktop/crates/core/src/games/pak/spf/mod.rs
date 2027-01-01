//! SPF, which gives the Pak Mods of Silver Palace switches, sliders and keys in the game.
//!
//! It is a module of Aurora's, which copies it into the game for one run. Its settings and the library stay outside:
//! a file in the game's folder tells it where they are, and goes with the Mods when the run ends
//! (`native/spf/docs/control-pipe.md`).

pub mod camera;
pub mod choices;
pub mod control;
pub mod key;
pub mod keys;
pub mod looks;
pub mod manifest;
pub mod motion;
pub mod page;
pub mod pipe;
pub mod roster;
pub(crate) mod running;
pub mod said;
pub mod settings;
pub mod state;
pub mod tools;

use std::fs;

use self::settings::{Applied, SpfField, SpfFile, SpfSettings, SpfValue, WearChange};
use super::aurora;
use crate::{
    games::{
        controllers::{self, ForSpf},
        definitions::SILVER_PALACE,
        ini_file::{Dialect, Wins},
        endfield::{
            control_pipe::{Control, ControlError},
            native_camera::{CameraField, CameraSettings, CameraValue},
            runtime_version::{Version, older_than},
        },
        settings as games,
    },
    i18n,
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
/// What Aurora calls the game.
const AURORA: &str = "sp";
const MODE: &str = "spfMode";
/// SPF's panel speaks the language of this program.
const FOLLOWS_LANGUAGE: &str = "spfFollowsLanguage";
/// The first SPF that has the camera, the movements and the other settings of its features.
pub(crate) const FEATURES_SINCE: Version = [1, 0, 6, 3];
/// The first one that changes the weather, the voices, the look of the squad and outfits, and has guests on a stage.
pub(crate) const LOOKS_SINCE: Version = [1, 0, 6, 12];
/// The player knows what changing the running game can mean for the account.
const LOOKS_ACCEPTED: &str = "spfLooksAccepted";

/// How SPF reads its files.
pub(in crate::games) const fn dialect(wins: Wins) -> Dialect {
    Dialect { wins, trailing_comments: true, max_bytes: 64 * 1024, texts: "desktop.spf.file" }
}

/// Its settings, saved states and log.
pub(crate) fn root() -> PathBuf {
    paths::data_root().join("SPF")
}

/// When SPF goes into the game.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpfMode {
    /// When an enabled Mod is made for it, a controller is read for the game, or one of its own features was set up.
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

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SpfStatus {
    pub mode: SpfMode,
    /// An enabled Mod is made for it.
    pub needed: bool,
    /// A controller goes through it.
    pub controller: bool,
    /// The player set something of its camera, picture or movements, or switched the looks on.
    pub features: bool,
    pub version: Option<String>,
    /// The short source commit.
    pub build: Option<String>,
    /// Why there is no package to load.
    pub error: Option<String>,
    pub updates: PackageUpdates,
    /// It is in the running game.
    pub running: bool,
    /// The build for the next start is from before the settings of the camera, the picture, movements and the rest.
    /// They can be set and take effect with an update.
    pub old: bool,
    /// The same for the looks: weather, voices, the squad, outfits and the stage.
    pub old_looks: bool,
    pub folder: PathBuf,
}

pub fn mode() -> SpfMode {
    let saved = games::game(SILVER_PALACE).map(|game| game.text(MODE)).unwrap_or_default();
    serde_json::from_value(saved.into()).unwrap_or_default()
}

pub fn set_mode(mode: SpfMode) -> Result<()> {
    games::update_game(SILVER_PALACE, |game| game.set(MODE, mode.name())).map(drop)
}

/// What was saved, and what the running game has of it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Saved<T> {
    pub settings: T,
    pub applied: Applied,
}

fn saved<T>(settings: T) -> Saved<T> {
    Saved { settings, applied: settings::hand_over(&control()) }
}

/// SPF of the running game. It says itself when it is not there.
pub fn control() -> Control {
    Control::new(&control::SPEC, root())
}

/// Whether the player was told what the looks can mean for the account.
pub fn looks_accepted() -> bool {
    games::game(SILVER_PALACE).and_then(|game| game.0.get(LOOKS_ACCEPTED).and_then(Value::as_bool)).unwrap_or_default()
}

pub fn accept_looks() -> Result<()> {
    games::update_game(SILVER_PALACE, |game| game.set(LOOKS_ACCEPTED, true)).map(drop)
}

/// Changes settings, with or without the game. `None` goes back to SPF's own.
pub fn set(changes: &[(SpfField, Option<SpfValue>)], wear: &[WearChange]) -> Result<Saved<SpfSettings>> {
    if changes.iter().any(|(field, _)| *field == SpfField::Language) {
        games::update_game(SILVER_PALACE, |game| game.set(FOLLOWS_LANGUAGE, false))?;
    }
    settings::write_all(&root(), changes, wear)?;
    Ok(saved(settings::read(&root())))
}

pub fn set_camera(changes: &[(CameraField, CameraValue)]) -> Result<Saved<CameraSettings>> {
    camera::write(&root(), changes)?;
    Ok(saved(camera::read(&root())))
}

/// Whether the panel speaks the language of this program. It does until a language was chosen, here or in the panel.
pub fn follows_language() -> bool {
    let chosen = settings::read(&root()).word(SpfField::Language);
    let own = games::game(SILVER_PALACE).and_then(|game| game.0.get(FOLLOWS_LANGUAGE).and_then(Value::as_bool));
    own.unwrap_or(chosen.is_empty() || chosen.eq_ignore_ascii_case("auto"))
}

/// Whether the camera, the picture or movements were set to something else than they are at first, or the looks are on.
fn features_in_use(root: &Path) -> bool {
    let settings = settings::read(root);
    let set = |field: &&SpfField| {
        let is_feature = matches!(field.file(), SpfFile::View | SpfFile::Motion);
        is_feature && settings.saved(**field).is_some_and(|value| *value != field.default_value())
    };
    SpfField::ALL.iter().find(set).is_some()
        || settings::LOOKS.into_iter().any(|field| settings.is_on(field))
        || camera::is_set_up(root)
}

fn own_language() -> &'static str {
    if i18n::language().starts_with("zh") { "zh" } else { "en" }
}

pub fn follow_language() -> Result<Saved<SpfSettings>> {
    games::update_game(SILVER_PALACE, |game| game.set(FOLLOWS_LANGUAGE, true))?;
    settings::write(&root(), &[(SpfField::Language, Some(own_language().into()))])?;
    Ok(saved(settings::read(&root())))
}

/// Whether the panel is light, which SPF keeps in memory while the game runs.
pub fn set_light_panel(light: bool) -> Result<()> {
    ensure!(!control().is_running(), t!("desktop.spf.panel.themeRunning"));
    state::set_light_panel(&root(), light)
}

/// Gives these Mods, or all of them, the author's own values again. Changed keys stay. The answer is how many had others.
pub fn forget(ids: Option<&[String]>) -> Result<usize> {
    let control = control();
    if !control.is_running() {
        return state::forget(&root(), ids);
    }
    let unknown = |error: ControlError| match error.remote() {
        Some("unknown_command") => Error::msg(t!("desktop.spf.updateForReset")),
        _ => error.into(),
    };
    let Some(ids) = ids else {
        let status = control.status()?;
        pipe::reset(&control, status.generation.unwrap_or_default(), None).map_err(unknown)?;
        return Ok(status.mods.unwrap_or_default() as usize);
    };
    for id in ids {
        let (generation, program) = keys::program(&control, id)?;
        pipe::reset(&control, generation, Some(program)).map_err(unknown)?;
    }
    Ok(ids.len())
}

/// What the player chose in the Mods of a folder.
pub fn saved_of(folder: &Path) -> Vec<state::SavedMod> {
    let state = state::read(&root());
    manifest::declared(folder).iter().filter_map(|declared| state.get(&declared.id).cloned()).collect()
}

pub(super) fn status(mods: &[PathBuf]) -> SpfStatus {
    let package = active_package(Component::Spf);
    let version = package.as_ref().ok().and_then(|(bundle, _)| bundle.manifest.version.clone());
    SpfStatus {
        mode: mode(),
        needed: mods.iter().any(|folder| manifest::is_used_by(folder)),
        controller: controllers::for_spf().is_some(),
        features: features_in_use(&root()),
        updates: component_package(Component::Spf).state(version.as_deref()),
        build: package.as_ref().ok().map(|(bundle, _)| bundle.manifest.build()),
        error: package.err().map(|error| error.to_string()),
        running: control::SPEC.game_process(&root()).is_some(),
        old: older_than(version.as_deref(), FEATURES_SINCE),
        old_looks: older_than(version.as_deref(), LOOKS_SINCE),
        version,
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
    games::notify_games_changed();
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
        SpfMode::Auto => {
            controller.is_some() || features_in_use(&root()) || mods.iter().any(|folder| manifest::is_used_by(folder))
        }
        SpfMode::Always => true,
        SpfMode::Off => false,
    };
    if !wanted {
        return None;
    }
    if let Err(error) = choices::settle(&root()) {
        warn!("[SPF] Choices for this start are left for the next: {error:#}");
    }
    let load = || {
        let (bundle, _) = active_package(Component::Spf)?;
        let module = bundle.files.get(MODULE).context(MODULE)?;
        fs::create_dir_all(root())?;
        // Without its file SPF takes this for its first run and brings its own Mods along.
        if root().join(SpfFile::Main.name()).exists()
            && follows_language()
            && let Err(error) = settings::write(&root(), &[(SpfField::Language, Some(own_language().into()))])
        {
            warn!("[SPF] The panel keeps its language: {error:#}");
        }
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
        detach(&game);
        fs::write(root().join("view.ini"), "[picture]\nbloom=game\n[camera]\n").unwrap();
        assert_eq!((attach(&game, &[]), listed().len()), (None, 0));
        fs::write(root().join("view.ini"), "[camera]\nmove_speed=8\n").unwrap();
        assert_eq!((attach(&game, &[]), listed().len()), (None, 1));
        fs::remove_file(root().join("view.ini")).unwrap();
        // The looks count only while they are on.
        for (file, text, loads) in [
            ("world.ini", "[world]\nenabled=off\nweather=rainy\n", 0),
            ("world.ini", "[world]\nenabled=on\n", 1),
            ("stage.ini", "[stage]\nmost=2\n[wear]\n1001=100102\n", 0),
            ("stage.ini", "[skins]\nenabled=on\n", 1),
        ] {
            fs::write(root().join(file), text).unwrap();
            assert_eq!((attach(&game, &[]), listed().len()), (None, loads), "{text}");
            detach(&game);
            fs::remove_file(root().join(file)).unwrap();
        }
        attach(&game, &[plain.clone(), coat.clone()]);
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
}
