//! SPF of Silver Palace: its settings, its keys, what the player saved in Mods, and the running game. Settings are files
//! and can be changed at any time; what asks the game fails with SPF's own words when it is not there.

use crate::{
    dialogs::{self, PickOptions},
    games::{
        definitions::SILVER_PALACE,
        endfield::hdr_windows::{self, with_auto_hdr},
        pak::{self, spf as service},
        silver_palace,
    },
    prelude::*,
    system::files,
};

pub use crate::games::{
    endfield::{
        control_pipe::{ControlStatus, HiddenReply},
        native_camera::{CameraAction, CameraFeature, CameraField, CameraSettings, CameraValue},
    },
    pak::spf::{
        Saved, SpfMode, SpfStatus,
        key::{SpfKey, key_label},
        camera::{is_for_flight, label as camera_label},
        keys::{
            FRAMEWORK, SpfKeyInactive, SpfKeyOwner, SpfKeyRow, SpfKeySource, SpfKeyTarget, SpfKeys, setting_label,
        },
        looks::{Arrival, Guest, SquadState, StageCommand, StageState, VoiceState, WorldState, blocked, language_name},
        manifest::Declared,
        pipe::{
            Active, ActiveCharacter, ActiveMod, CameraBlock, CameraMode, CameraState, Component, Components, Cost, Features,
            HudState, KeyChange, LoadError, LoadErrors, MediaState, MediaTextures, MotionCommand, MotionSet, MotionSets, MotionState, Perf, Playing,
            Scene, Severity, Slot, Slots, ViewCommand, ViewState, Widget, WidgetPart,
        },
        roster::{Known, Outfit, Performer, Roster},
        said,
        settings::{Applied, SpfField, SpfFile, SpfProblem, SpfSettings, SpfValue, WearChange},
        state::{SavedMod, SavedState},
    },
};

/// What can be set, as it is saved.
pub fn settings() -> SpfSettings {
    service::settings::read(&service::root())
}

/// Changes settings, with or without the game. `None` goes back to SPF's own.
pub fn set(changes: &[(SpfField, Option<SpfValue>)]) -> Result<Saved<SpfSettings>> {
    set_all(changes, &[])
}

/// The same with the outfits characters show.
pub fn set_all(changes: &[(SpfField, Option<SpfValue>)], wear: &[WearChange]) -> Result<Saved<SpfSettings>> {
    let keys = changes.iter().map(|(field, _)| field.name().to_owned());
    let keys: Vec<_> = keys.chain(wear.iter().map(|(pawn, _)| format!("wear {pawn}"))).collect();
    operation_log::run("settings:spf", json!({ "keys": keys }), || service::set(changes, wear))
}

/// Whether the player was told what changing the running game can mean for the account.
pub fn looks_accepted() -> bool {
    service::looks_accepted()
}

pub fn accept_looks() -> Result<()> {
    operation_log::run("settings:spf-looks", (), service::accept_looks)
}

/// Whether the panel speaks the language of this program.
pub fn follows_language() -> bool {
    service::follows_language()
}

pub fn follow_language() -> Result<Saved<SpfSettings>> {
    operation_log::run("settings:spf", json!({ "keys": ["language"] }), service::follow_language)
}

/// Whether the panel is light. It is changed in the panel itself while the game runs.
pub fn light_panel() -> bool {
    service::state::light_panel(&service::root())
}

pub fn set_light_panel(light: bool) -> Result<()> {
    operation_log::run("settings:spf", json!({ "keys": ["light_theme"] }), || service::set_light_panel(light))
}

pub fn camera() -> CameraSettings {
    service::camera::read(&service::root())
}

pub fn set_camera(changes: &[(CameraField, CameraValue)]) -> Result<Saved<CameraSettings>> {
    let keys: Vec<_> = changes.iter().map(|(field, _)| field.name()).collect();
    operation_log::run("settings:spf-camera", json!({ "keys": keys }), || service::set_camera(changes))
}

/// Every key SPF answers, with the ones of enabled Mods.
pub fn keys() -> SpfKeys {
    pak::spf_keys()
}

/// Changes a key and answers with all of them.
pub fn set_key(target: &SpfKeyTarget, change: &KeyChange) -> Result<Saved<SpfKeys>> {
    operation_log::run("settings:spf-key", json!({ "name": target, "choice": change }), || {
        let applied = service::keys::change(&service::root(), &service::control(), target, change)?;
        Ok(Saved { settings: keys(), applied })
    })
}

/// Whether the keys of a Mod answer.
pub fn set_mod_keys(mod_id: &str, on: bool) -> Result<Saved<SpfKeys>> {
    operation_log::run("settings:spf-mod-keys", json!({ "id": mod_id, "enabled": on }), || {
        let applied = service::keys::set_answers(&service::root(), &service::control(), mod_id, on)?;
        Ok(Saved { settings: keys(), applied })
    })
}

/// What the manifests of a Mod say about it.
pub fn declared(folder: &Path) -> Vec<Declared> {
    service::manifest::declared(folder)
}

/// What the enabled Mods are called in the library, by their ids in lower case. SPF tells only the ids.
pub fn mod_names() -> std::collections::HashMap<String, String> {
    pak::spf_names()
}

/// The values and keys the player changed in the Mod of a folder, by manifest.
pub fn saved_of(folder: &Path) -> Vec<SavedMod> {
    service::saved_of(folder)
}

/// How many Mods have something saved.
pub fn saved_mods() -> usize {
    let state = service::state::read(&service::root());
    state.mods.keys().filter(|id| state.has_choices(id)).count()
}

/// Gives Mods, by their ids, the author's own values again. Changed keys stay. The answer is how many had others.
pub fn forget(ids: Option<&[String]>) -> Result<usize> {
    operation_log::run("settings:spf-forget", json!({ "keys": ids }), || service::forget(ids))
}

/// Whether the game runs with SPF.
pub fn is_running() -> bool {
    service::control().is_running()
}

/// SPF in the running game, with the commands it has.
pub fn live() -> Result<(ControlStatus, Features)> {
    let status = service::control().status()?;
    let features = Features::new(status.features.clone());
    Ok((status, features))
}

pub fn set_hidden(hidden: bool) -> Result<HiddenReply> {
    operation_log::run("spf:hide", json!({ "enabled": hidden }), || Ok(service::control().set_hidden(hidden)?))
}

pub fn active() -> Result<Active> {
    Ok(service::pipe::active(&service::control())?)
}

pub fn view(command: &ViewCommand) -> Result<ViewState> {
    operation_log::run("spf:view", command, || Ok(service::pipe::view(&service::control(), command)?))
}

pub fn world() -> Result<WorldState> {
    Ok(service::looks::world(&service::control())?)
}

pub fn voice() -> Result<VoiceState> {
    Ok(service::roster::voice(&service::root(), &service::control())?)
}

pub fn squad() -> Result<SquadState> {
    Ok(service::looks::squad(&service::control())?)
}

/// What the game said about its characters and voices the last time it ran.
pub fn known() -> Known {
    service::roster::known(&service::root())
}

/// Everybody who can be dressed or called, from the running game or as they were the last time.
pub fn roster() -> Roster {
    let control = service::control();
    let is_served = control.is_running() && service::pipe::features(&control).is_ok_and(|features| features.has("stage"));
    service::roster::read(&service::root(), &control, is_served)
}

pub fn stage(command: &StageCommand) -> Result<StageState> {
    let run = || {
        service::looks::stage(&service::control(), command).map_err(|error| match (command, error.remote()) {
            (StageCommand::Call { .. }, Some("range")) => Error::msg(t!("desktop.spf.stage.full")),
            _ => error.into(),
        })
    };
    // A slider puts somebody elsewhere many times a second.
    if matches!(command, StageCommand::State | StageCommand::Place { .. }) { run() } else { operation_log::run("spf:stage", command, run) }
}

/// The folder of the works for SPF's movements.
pub fn motion_folder() -> PathBuf {
    service::motion::folder(&service::root(), &settings())
}

/// The works, from the running game or from their folder.
pub fn motion_sets() -> MotionSets {
    let control = service::control();
    if control.is_running() {
        match service::pipe::motion_sets(&control) {
            Ok(sets) => return sets,
            Err(error) => debug!("[SPF] the works come from their folder: {error}"),
        }
    }
    service::motion::works(&motion_folder())
}

pub fn motion(command: &MotionCommand) -> Result<MotionState> {
    operation_log::run("spf:motion", command, || Ok(service::pipe::motion(&service::control(), command)?))
}

/// Lets the user pick the folder of the works. Nothing when canceled.
pub fn choose_motion_folder() -> Result<Option<Saved<SpfSettings>>> {
    let title = t!("desktop.spf.motion.pickFolder");
    let options = PickOptions { title, default_path: Some(motion_folder()), ..Default::default() };
    let Some(folder) = dialogs::pick_folder(&options) else { return Ok(None) };
    set(&[(SpfField::MotionFolder, Some(folder.to_string_lossy().as_ref().into()))]).map(Some)
}

pub fn open_motion_folder() -> Result<()> {
    operation_log::run("spf:open-motion-folder", (), || {
        let folder = motion_folder();
        std::fs::create_dir_all(&folder)?;
        files::open_path(&folder)
    })
}

/// What Mods have in use of their own files. `stop` ends sounds and sequences first.
pub fn media(stop: bool) -> Result<MediaState> {
    Ok(service::pipe::media(&service::control(), stop)?)
}

/// What is wrong with the manifests of loaded Mods.
pub fn errors() -> Result<LoadErrors> {
    Ok(service::pipe::errors(&service::control())?)
}

pub fn perf() -> Result<Perf> {
    Ok(service::pipe::perf(&service::control())?)
}

/// Writes a snapshot of the running SPF and shows it in its folder.
pub fn export_diagnostics() -> Result<PathBuf> {
    operation_log::run("spf:diagnostics", (), || {
        let file = service::pipe::diagnostics(&service::control())?;
        files::reveal(&file)?;
        Ok(file)
    })
}

/// A log that says why something did not work.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SpfLog {
    Spf,
    Aurora,
}

fn log_file(log: SpfLog) -> Option<PathBuf> {
    match log {
        SpfLog::Spf => Some(service::root().join("spf.log")).filter(|file| file.is_file()),
        SpfLog::Aurora => pak::aurora::logs(&pak::loader(SILVER_PALACE).ok()?.path, 1).pop(),
    }
}

/// Which logs there are.
pub fn logs() -> Vec<SpfLog> {
    [SpfLog::Spf, SpfLog::Aurora].into_iter().filter(|log| log_file(*log).is_some()).collect()
}

pub fn open_log(log: SpfLog) -> Result<()> {
    operation_log::run("spf:open-log", log, || {
        let file = log_file(log).with_context(|| t!("desktop.spf.diagnostics.noLog"))?;
        files::open_path(&file)
    })
}

pub fn components() -> Result<Components> {
    Ok(service::pipe::components(&service::control())?)
}

pub fn slots(component: u32) -> Result<Slots> {
    Ok(service::pipe::slots(&service::control(), component)?)
}

/// Has a component, or one slot of it, blink. SPF ends that 10 seconds after the last call.
pub fn mark(component: u32, slot: Option<u32>, on: bool) -> Result<()> {
    Ok(service::pipe::mark(&service::control(), component, slot, on)?)
}

pub fn sample(component: u32) -> Result<String> {
    Ok(service::pipe::sample(&service::control(), component)?)
}

/// The program that draws the game.
fn client() -> Option<PathBuf> {
    pak::program_folder(SILVER_PALACE).map(|folder| folder.join(silver_palace::paths::PROCESS))
}

/// Whether Windows widens the picture of the game to HDR. Nothing without the game.
pub fn auto_hdr() -> Result<Option<bool>> {
    client().map(|client| Ok(hdr_windows::read(&client)?.auto_hdr())).transpose()
}

pub fn set_auto_hdr(on: bool) -> Result<()> {
    operation_log::run("settings:auto-hdr", json!({ "gameId": SILVER_PALACE, "enabled": on }), || {
        let client = client().with_context(|| t!("desktop.spf.picture.gameMissing"))?;
        let before = hdr_windows::read(&client)?;
        hdr_windows::write(&client, Some(&with_auto_hdr(before.app.as_deref(), on)))
    })
}
