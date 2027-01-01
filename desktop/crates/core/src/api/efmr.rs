//! EFMR of Endfield while the game runs, and the settings of its newer features. Settings are files and can be changed at
//! any time; what asks the game fails with its own words when it is not there. An EFMR from before a feature is told by
//! [`is_missing`] and by settings that are not there.

use crate::{
    games::endfield::{
        control_pipe::{Control, ControlError, Failure},
        efmr_binds, efmr_control, efmr_live as live, efmr_motion, efmr_voice_packs, efmr_voices, service,
    },
    overlay::{mod_comparison, mod_controls},
    prelude::*,
    support::dialogs::{self, FileFilter, PickOptions},
    system::files,
};

pub use crate::games::{
    endfield::{
        FileFault,
        control_pipe::ControlStatus,
        efmr_binds::{Bind, BindAction, BindChange, BindGroup, BindKind, BindSettings, BindTarget, recorded as recorded_bind},
        efmr_cloth::{ClothChange, ClothRule, ClothSettings, ClothValue},
        efmr_dash::{DashChange, DashSettings, KNOWN as KNOWN_DASHERS},
        efmr_live::{
            CompareState, Comparison, Dancer, Dash, DashSupport, Dasher, FrameTimes, Layer, LayerChange, Layers, LayersState, Load, LoadedPack, Login, Motion,
            MotionCommand, Need, Pack, Packs, PerfCommand, Performance, Phase, PhoneLayout, Placed, Play, Spot, Standing, Switched, Voices,
        },
        efmr_login::{LoginChange, LoginSettings},
        efmr_motion::{MotionField, MotionSettings, MotionValue, PARTNERS},
        efmr_names::{ModName, ModNames, character_name, characters},
        efmr_voice_packs::{PackImport, VoicePack, is_pack as is_voice_pack},
        efmr_voices::{VoiceChange, VoiceLanguage, VoiceSettings},
    },
    mmd::{MotionSet, MotionSets},
};

fn control() -> Control {
    efmr_control::control(&service::efmr().root)
}

/// Whether an error says that the running EFMR is from before what was asked.
pub fn is_missing(error: &Error) -> bool {
    error.downcast_ref::<ControlError>().is_some_and(live::is_missing)
}

/// What the running game said when it was asked for something that changes all the time.
#[derive(Clone, Debug, PartialEq)]
pub enum Heard<T> {
    /// The game does not run, or has no EFMR in this run.
    Absent,
    /// Its EFMR is from before the command.
    Old,
    /// Something else has the pipe. Ask again.
    Busy,
    /// It runs and does not answer.
    Silent(String),
    Said(T),
}

pub(super) fn heard<T>(answer: std::result::Result<Option<T>, ControlError>) -> Heard<T> {
    match answer {
        Ok(Some(answer)) => Heard::Said(answer),
        Ok(None) => Heard::Busy,
        Err(error) if live::is_missing(&error) || error.failure == Failure::TooOld => Heard::Old,
        Err(error) if error.failure == Failure::NotRunning => Heard::Absent,
        Err(error) => Heard::Silent(error.to_string()),
    }
}

/// Whether the game runs with EFMR. Cheap.
pub fn is_running() -> bool {
    control().is_running()
}

/// EFMR in the running game. Costs the game nothing.
pub fn status() -> Heard<ControlStatus> {
    heard(control().status_if_free())
}

/// The works of the running game and what plays.
pub fn motion() -> Heard<Motion> {
    heard(live::motion_if_free(&control()))
}

/// Answers with how it is after the command.
pub fn play(command: MotionCommand) -> Result<Motion> {
    operation_log::run("efmr:motion", command, || Ok(live::play(&control(), command)?))
}

/// Puts a dancer, or the stage with 0, elsewhere. Not in the log, which a single drag would fill.
pub fn place(dancer: u32, spot: Spot) -> Result<Motion> {
    Ok(live::play(&control(), MotionCommand::Place { dancer, spot })?)
}

/// What became of settings for performances that were just saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionReload {
    /// The game does not run. It reads them when it starts.
    Later,
    /// The game has them, and what plays goes on.
    Done,
    /// The running EFMR is from before this. It reads them with its scripts.
    WithScripts,
}

/// Has the running game read the settings of performances and their folder again, and nothing else.
pub fn reload_motion() -> Result<MotionReload> {
    let control = control();
    if !control.is_running() {
        return Ok(MotionReload::Later);
    }
    operation_log::run("efmr:reload-motion", (), || match live::reload_motion(&control) {
        Ok(()) => Ok(MotionReload::Done),
        Err(error) if live::is_unread(&error) => Ok(MotionReload::WithScripts),
        Err(error) => Err(error.into()),
    })
}

/// Plays the work of a folder. Its place in the list changes with the folder, so it is looked up first.
pub fn play_work(id: &str) -> Result<Motion> {
    operation_log::run("efmr:play", json!({ "id": id }), || {
        let control = control();
        let start = || {
            let listed = live::motion(&control)?;
            let set = listed.sets.iter().find(|set| set.id == id).with_context(|| t!("desktop.efmr.motion.gone"))?;
            Ok(live::play(&control, MotionCommand::Play { library: listed.library, set: set.index })?)
        };
        // The folder was read again in between.
        let is_stale = |error: &Error| error.downcast_ref::<ControlError>().and_then(ControlError::remote) == Some("stale");
        start().or_else(|error: Error| if is_stale(&error) { start() } else { Err(error) })
    })
}

/// Puts dancers, and the stage as 0, back to where a performance has them.
pub fn reset_places(dancers: &[u32]) -> Result<Motion> {
    operation_log::run("efmr:motion", json!({ "keys": dancers }), || {
        let control = control();
        let mut motion = live::motion(&control)?;
        for dancer in dancers {
            motion = live::play(&control, MotionCommand::ResetPlace(*dancer))?;
        }
        Ok(motion)
    })
}

/// What is set for performances. Nothing when EFMR is not installed or plays none.
pub fn motion_settings() -> Option<MotionSettings> {
    service::efmr().motion()
}

/// Changes how performances play, which a running game takes over with [`reload_motion`]. `None` goes back to EFMR's own.
pub fn set_motion(changes: &[(MotionField, Option<MotionValue>)]) -> Result<MotionSettings> {
    let keys: Vec<_> = changes.iter().map(|(field, _)| field.key()).collect();
    operation_log::run("settings:efmr-motion", json!({ "keys": keys }), || service::efmr().set_motion(changes))
}

/// The works as their folder has them, for when the game does not run.
pub fn works() -> MotionSets {
    efmr_motion::works(&service::efmr().root)
}

/// The folder of the works, which may not exist yet.
pub fn motion_folder() -> PathBuf {
    efmr_motion::folder(&service::efmr().root)
}

/// Where a settings file of EFMR is.
pub fn settings_file(name: &str) -> PathBuf {
    service::efmr().root.join(name)
}

pub fn open_motion_folder() -> Result<()> {
    operation_log::run("efmr:open-motion-folder", (), || {
        let folder = motion_folder();
        std::fs::create_dir_all(&folder)?;
        files::open_path(&folder)
    })
}

/// Changes how the cloth of the squad behaves. A running game takes it over on its next reload, as it does the next two.
pub fn set_cloth(change: &ClothChange) -> Result<ClothSettings> {
    operation_log::run("settings:efmr-cloth", change, || service::efmr().set_cloth(change))
}

pub fn set_voice(change: &VoiceChange) -> Result<VoiceSettings> {
    operation_log::run("settings:efmr-voices", change, || service::efmr().set_voice(change))
}

/// The game's names of those who have spoken since it was started last, the latest first.
pub fn heard_speakers() -> Vec<String> {
    efmr_voices::heard(&service::efmr().root)
}

/// Copies packs of voices to EFMR and uses them. It asks about those that are there already.
pub fn import_voice_packs(sources: &[PathBuf]) -> Result<PackImport> {
    operation_log::run("efmr:import-voices", json!({ "paths": sources }), || service::efmr().import_voice_packs(sources))
}

/// Lets the user pick packs of voices. Nothing when canceled.
pub fn pick_voice_packs() -> Result<Option<PackImport>> {
    let filters = vec![FileFilter { name: t!("desktop.efmr.packs.title"), extensions: vec!["bevoice".into()] }];
    let options = PickOptions { title: t!("desktop.efmr.packs.pick"), filters, ..Default::default() };
    let files = dialogs::pick_files(&options);
    if files.is_empty() { Ok(None) } else { import_voice_packs(&files).map(Some) }
}

/// Moves a pack of voices to the recycle bin.
pub fn remove_voice_pack(file: &str) -> Result<VoiceSettings> {
    operation_log::run("efmr:remove-voices", json!({ "name": file }), || service::efmr().remove_voice_pack(file))
}

pub fn open_voice_folder() -> Result<()> {
    operation_log::run("efmr:open-voice-folder", (), || {
        let folder = efmr_voice_packs::folder(&service::efmr().root);
        std::fs::create_dir_all(&folder)?;
        files::open_path(&folder)
    })
}

/// Who stands at the login. The game shows it the next time it gets there, once it has read the change.
pub fn set_login(change: &LoginChange) -> Result<LoginSettings> {
    operation_log::run("settings:efmr-login", change, || service::efmr().set_login(change))
}

pub fn set_dash(change: &DashChange) -> Result<DashSettings> {
    operation_log::run("settings:efmr-dash", change, || service::efmr().set_dash(change))
}

/// The voices, the login and the dashes of the running game.
pub fn play_state() -> Heard<Play> {
    heard(live::play_if_free(&control()))
}

/// How the layout of phones stands in the running game. Nothing for what it does not tell now.
pub fn phone_layout() -> Option<PhoneLayout> {
    live::phone_if_free(&control()).ok()??
}

/// When the options were written last. Keys in the game write them too.
pub fn options_written() -> Option<std::time::SystemTime> {
    std::fs::metadata(settings_file("efmr-options.ini")).ok()?.modified().ok()
}

/// Gives something of a Mod a key of the player's own, or takes it away.
pub fn set_bind(change: &BindChange) -> Result<BindSettings> {
    operation_log::run("settings:efmr-binds", change, || service::efmr().set_bind(change))
}

/// What the loaded Mods have that can get a key. Fails without the game.
pub fn bind_targets() -> Result<Vec<BindGroup>> {
    let control = control();
    let (listed, files) = efmr_binds::ask(&control)?;
    Ok(efmr_binds::targets(&mod_controls::efmr_groups(&control, &listed), &listed.list, &files))
}

/// Has the running game read scripts and settings again. Nothing without the game.
pub fn reload() -> Result<()> {
    let control = control();
    if !control.is_running() {
        return Ok(());
    }
    operation_log::run("efmr:reload", (), || Ok(control.reload().map(drop)?))
}

/// What the folders of the running game are called in the library.
pub fn mod_names() -> ModNames {
    ModNames::new(&service::efmr().root)
}

/// The Mods the running game has loaded, with those that were left out of this run.
pub fn packs() -> Heard<Packs> {
    heard(live::packs(&control()).map(Some))
}

/// Leaves Mods out of this run or takes them in again. Their files stay as they are. `generation` is that of the list.
pub fn switch_packs(generation: u32, packs: &[u32], on: bool) -> Result<(Switched, Packs)> {
    operation_log::run("efmr:switch-packs", json!({ "keys": packs, "enabled": on }), || {
        Ok(live::switch_packs(&control(), generation, packs, on)?)
    })
}

/// Whether the keys of Mods answer in this run.
pub fn answer_keys(generation: u32, packs: &[u32], on: bool) -> Result<Packs> {
    operation_log::run("efmr:answer-keys", json!({ "keys": packs, "enabled": on }), || {
        Ok(live::answer_keys(&control(), generation, packs, on)?)
    })
}

/// The parts of the game's interface. Ask again only while it is connecting.
pub fn layers() -> Heard<Layers> {
    heard(live::layers(&control()).map(Some))
}

/// Hides parts of the game's interface in this run, or shows them again.
pub fn change_layers(change: &LayerChange) -> Result<()> {
    operation_log::run("efmr:layers", change, || {
        live::change_layers(&control(), change).map_err(|error| match error.remote() {
            Some("not_found") => coded("gone", t!("desktop.efmr.layers.gone")),
            _ => error.into(),
        })
    })
}

/// How the game runs and what its Mods take of it. It starts to measure with the first question.
pub fn performance() -> Heard<Performance> {
    heard(live::performance_if_free(&control()))
}

/// Shows the small panel in the game, or hides it.
pub fn show_panel(on: bool) -> Result<Performance> {
    let command = if on { PerfCommand::Show } else { PerfCommand::Hide };
    operation_log::run("efmr:performance", command, || Ok(live::measure(&control(), command)?))
}

/// Measures the scene with the Mods and without them, which takes eight seconds. The in-game window hides meanwhile.
pub fn compare() -> Result<Performance> {
    operation_log::run("efmr:performance", PerfCommand::Compare, || mod_comparison::run(&control()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::endfield::efmr_control::SPEC;

    #[test]
    fn an_answer_says_what_to_show() {
        let error = |failure| heard::<()>(Err(SPEC.error(failure)));
        let refused = |name: &str| Failure::Remote { error: name.into(), reason: None, detail: None };
        assert_eq!(heard(Ok(Some(1))), Heard::Said(1));
        assert_eq!(heard::<()>(Ok(None)), Heard::Busy);
        assert_eq!([error(Failure::TooOld), error(refused("unknown_command"))], [Heard::Old, Heard::Old]);
        assert_eq!(error(Failure::NotRunning), Heard::Absent);
        assert!(matches!(error(refused("not_ready")), Heard::Silent(_)) && matches!(error(Failure::NotElevated), Heard::Silent(_)));
        assert!(is_missing(&SPEC.error(refused("unknown_command")).into()) && !is_missing(&Error::msg("x")));
    }
}
