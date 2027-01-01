//! The engine every importer shares, 3DMigoto in the build of this organization: its control channel, and the features
//! the player sets in files of its own beside `d3dx.ini`, `mira-*.ini`.
//!
//! The same files and the same channel serve Wuthering Waves on Direct3D 11 and, through the `wwmi-dx12` add-on, on
//! Direct3D 12. Older builds and those of the original authors have none of it. What a build can do is told by the
//! files it names and, while the game runs, by the `features` of its answer. Everything can be set in any case.

pub mod binds;
pub mod camera;
pub mod control;
pub mod faces;
pub mod game;
pub mod keys;
pub mod library;
pub mod matches;
pub mod packs;
pub mod pipe;
pub mod run_log;
pub mod said;
pub mod settings;
pub mod support;
pub mod works;

use self::{
    pipe::RefusedFile,
    settings::{EngineField, EngineFile, EngineSettings, EngineValue, WidgetRule},
    support::Support,
};
use super::{
    definitions::{self, AZUR_PROMILIA, WUTHERING_WAVES},
    endfield::{
        control_pipe::{Control, ControlError, Failure},
        native_camera::{CameraField, CameraSettings, CameraValue},
    },
    mmd::{Placed, Spot},
    settings as games,
    wuwa::dx12,
};
use crate::prelude::*;

pub use control::control_for;

/// What carries the engine into the game.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    /// The importer's `d3d11.dll`.
    #[default]
    Dx11,
    /// The `wwmi-dx12` add-on, which reads the importer's folder.
    Dx12,
}

/// The engine of a game, in the importer's folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Engine {
    pub game_id: String,
    pub root: PathBuf,
    pub backend: Backend,
    /// The program the engine is part of. Nothing when it is not installed.
    runtime: Option<PathBuf>,
    /// The add-on's own settings, in the game's folder.
    addon: Option<PathBuf>,
}

impl Engine {
    /// Nothing for a game without an importer, or without a folder for it.
    pub fn of(game_id: &str) -> Option<Self> {
        if definitions::importer(game_id).is_none() && game_id != AZUR_PROMILIA {
            return None;
        }
        let root = games::game_paths(game_id).folder_mods?.parent()?.to_path_buf();
        let is_dx12 = game_id == WUTHERING_WAVES && games::game(game_id).is_some_and(|game| game.flag("wuwaDx12Enabled", false));
        let engine = Self { game_id: game_id.to_owned(), backend: Backend::Dx11, runtime: None, addon: None, root };
        if !is_dx12 {
            return Some(Self { runtime: Some(engine.root.join("d3d11.dll")), ..engine });
        }
        let addon = dx12::addon_files();
        let (runtime, addon) = addon.map(|files| (files.program, files.settings)).unzip();
        Some(Self { backend: Backend::Dx12, runtime, addon, ..engine })
    }

    pub(crate) fn required(game_id: &str) -> Result<Self> {
        Self::of(game_id).with_context(|| t!("desktop.engine.notes.missing"))
    }

    /// The importer is in its folder, so there is something that reads the settings.
    pub fn is_installed(&self) -> bool {
        self.root.join("d3dx.ini").is_file()
    }

    /// The program that is the engine, or carries it, is there.
    pub fn is_loadable(&self) -> bool {
        self.runtime.as_ref().is_some_and(|runtime| runtime.is_file())
    }

    /// Every file of settings has a place.
    pub fn is_located(&self) -> bool {
        self.backend == Backend::Dx11 || self.addon.is_some()
    }

    pub fn support(&self) -> Support {
        self.runtime.as_deref().map(support::of_file).unwrap_or_default()
    }

    pub fn control(&self) -> Control {
        Control::new(&control::SPEC, &self.root).in_client_of(&self.game_id, self.runtime.clone())
    }
}

/// Whether a change is in the running game.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Applied {
    pub running: bool,
    /// The game has it. Otherwise it comes with the next start.
    pub applied: bool,
    /// Why it has not, for the player.
    pub note: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Saved<T> {
    pub settings: T,
    pub applied: Applied,
}

/// How a running game learns of a change.
enum Handover {
    /// With everything else, which takes the game as long as a reload by its key.
    Reload,
    /// Without the scripts, in a build that can do that. These are the files that changed.
    Settings(Vec<&'static str>),
    /// Without one, through options of the movements: a name and a value.
    Movement(Vec<(EngineField, String)>),
    Lens(CameraValue),
    /// The add-on reads its own settings only at the start.
    NextStart,
}

fn hand_over(control: &Control, way: Handover) -> Applied {
    if !control.is_running() {
        return Applied::default();
    }
    let done: std::result::Result<(), ControlError> = match way {
        Handover::NextStart => {
            return Applied { running: true, applied: false, note: Some(t!("desktop.engine.savedForStart")) };
        }
        Handover::Reload => control.reload().map(drop),
        Handover::Settings(files) => match pipe::read_settings(control, &files) {
            Ok(Some(read)) => match read.failed.into_iter().next() {
                Some(RefusedFile { file, line, problem }) => {
                    warn!("[Engine] {file}: {problem}");
                    let note = match line {
                        Some(line) => t!("desktop.engine.settingsRefusedLine", file = file, line = line),
                        None => t!("desktop.engine.settingsRefused", file = file),
                    };
                    return Applied { running: true, applied: false, note: Some(note) };
                }
                // Part of it is for the scripts.
                None if read.reload => control.reload().map(drop),
                None => Ok(()),
            },
            Ok(None) => control.reload().map(drop),
            Err(error) => Err(error),
        },
        Handover::Movement(changes) => pipe::set_movement(control, &changes),
        Handover::Lens(fov) => pipe::set_lens(control, &fov),
    };
    match done {
        Ok(()) => Applied { running: true, applied: true, note: None },
        Err(error) => {
            debug!("[Engine] a setting waits for the next start: {error}");
            let note = match error.failure {
                // Runtimes from before the channel read the file with their next reload or not at all.
                Failure::TooOld => t!("desktop.engine.savedForUpdate"),
                // This build does not have what the setting is for.
                Failure::Remote { ref error, .. } if error == "not_found" => t!("desktop.engine.savedForUpdate"),
                _ => t!("desktop.engine.savedNot", reason = error),
            };
            Applied { running: true, applied: false, note: Some(note) }
        }
    }
}

/// `settings` are those after the changes.
fn way_of(engine: &Engine, settings: &EngineSettings, changes: &[(EngineField, Option<EngineValue>)]) -> Handover {
    let file = |field: EngineField| field.file(engine.backend);
    if changes.iter().all(|(field, _)| file(*field) == Some(EngineFile::Addon)) {
        return Handover::NextStart;
    }
    let of_movement = |(field, _): &(EngineField, Option<EngineValue>)| {
        Some((*field, field.movement_option(&settings.get(*field))?))
    };
    if let Some(changes) = changes.iter().map(of_movement).collect::<Option<Vec<_>>>() {
        return Handover::Movement(changes);
    }
    // These are part of how the scripts are loaded.
    let of_scripts = |field| matches!(field, EngineField::Copies | EngineField::HudKey) || file(field) == Some(EngineFile::Options);
    if changes.iter().any(|(field, _)| of_scripts(*field)) {
        return Handover::Reload;
    }
    let mut files: Vec<&'static str> = changes.iter().filter_map(|(field, _)| Some(file(*field)?.name())).collect();
    files.sort_unstable();
    files.dedup();
    Handover::Settings(files)
}

/// Changes settings, with or without the game. `None` goes back to the engine's own.
pub fn set(game_id: &str, changes: &[(EngineField, Option<EngineValue>)]) -> Result<Saved<EngineSettings>> {
    let engine = Engine::required(game_id)?;
    set_in(&engine, &engine.control(), changes)
}

fn set_in(
    engine: &Engine,
    control: &Control,
    changes: &[(EngineField, Option<EngineValue>)],
) -> Result<Saved<EngineSettings>> {
    settings::write(engine, changes)?;
    let settings = settings::read(engine);
    let applied = hand_over(control, way_of(engine, &settings, changes));
    Ok(Saved { settings, applied })
}

/// Changes what single controls of the game's interface do. `None` leaves one to its group.
pub fn set_widgets(game_id: &str, rules: &[(String, Option<WidgetRule>)]) -> Result<Saved<EngineSettings>> {
    let engine = Engine::required(game_id)?;
    settings::write_widgets(&engine, rules)?;
    Ok(Saved { settings: settings::read(&engine), applied: reread(&engine, EngineFile::Game) })
}

/// Has a running game read a file again that is as it was, which ends the pause after a crash.
pub fn retry_game(game_id: &str) -> Result<Applied> {
    let engine = Engine::required(game_id)?;
    settings::touch(&engine, EngineFile::Game)?;
    Ok(reread(&engine, EngineFile::Game))
}

fn reread(engine: &Engine, file: EngineFile) -> Applied {
    hand_over(&engine.control(), Handover::Settings(vec![file.name()]))
}

pub fn set_camera(game_id: &str, changes: &[(CameraField, CameraValue)]) -> Result<Saved<CameraSettings>> {
    let engine = Engine::required(game_id)?;
    let had_file = camera::read(&engine).exists;
    camera::write(&engine, changes)?;
    let way = match changes {
        [(CameraField::Fov, fov)] if had_file => Handover::Lens(fov.clone()),
        _ => Handover::Settings(vec![camera::FILE]),
    };
    Ok(Saved { settings: camera::read(&engine), applied: hand_over(&engine.control(), way) })
}

/// Puts dancers, and the stage as 0, elsewhere, or back without a spot: at once while a performance plays, otherwise
/// for the next one. The answer is who stands elsewhere then.
pub fn place(game_id: &str, moves: &[(u32, Option<Spot>)]) -> Result<Vec<Placed>> {
    let engine = Engine::required(game_id)?;
    place_in(&engine, &engine.control(), moves)
}

fn place_in(engine: &Engine, control: &Control, moves: &[(u32, Option<Spot>)]) -> Result<Vec<Placed>> {
    let state = control.is_running().then(|| pipe::stage(control, &pipe::StageCommand::State).ok()).flatten();
    if let Some(mut state) = state.filter(|state| state.is_busy() && state.places.is_some()) {
        for (dancer, spot) in moves {
            state = pipe::place(control, *dancer, *spot)?;
        }
        return Ok(state.places.unwrap_or_default());
    }
    settings::write_places(engine, moves)?;
    hand_over(control, Handover::Settings(vec![EngineFile::Stage.name()]));
    Ok(settings::read(engine).places)
}

/// Has a running game list the works again, with the faces that are written down beside them.
pub(crate) fn reload_works(engine: &Engine) -> Applied {
    reread(engine, EngineFile::Stage)
}

/// Has a running game read the files again after something beside the settings changed.
pub(crate) fn reload(engine: &Engine) -> Applied {
    hand_over(&engine.control(), Handover::Reload)
}

#[cfg(test)]
pub(super) mod tests {
    use super::{settings::EngineField::*, *};
    use crate::games::endfield::control_pipe::{
        Overrides,
        tests::{Answer, FakePipe},
    };

    pub fn engine(root: &Path) -> Engine {
        let addon = Some(root.join("wwmi_dx12.ini"));
        Engine { game_id: WUTHERING_WAVES.into(), root: root.into(), backend: Backend::Dx11, runtime: None, addon }
    }

    /// An engine that can do everything.
    pub fn newest(root: &Path) -> Engine {
        let names = [
            "XXMI.Control.",
            "mira-match.ini",
            "mira-camera.ini",
            "mira-display.ini",
            "mira-video.ini",
            "mira-media.ini",
            "mira-game.ini",
        ];
        let entries = EngineField::ALL.iter().filter_map(|field| field.addon_key());
        let wide = names.into_iter().chain(entries).flat_map(|name| name.encode_utf16().chain([0])).flat_map(u16::to_le_bytes);
        let runtime = root.join("engine.dll");
        let later = b"mira-rigs\0place_turn_left\0guess_faces\0take_input\0outline_width\0mip chains\0hitches\0missing_pack\0not_a_person\0";
        std::fs::write(&runtime, wide.chain(later.iter().copied()).collect::<Vec<u8>>()).unwrap();
        Engine { runtime: Some(runtime), ..engine(root) }
    }

    #[test]
    fn a_running_game_gets_a_change_in_the_cheapest_way_that_takes_it() {
        let folder = tempfile::tempdir().unwrap();
        let engine = engine(folder.path());
        let pipe = FakePipe::serve(|request| match request.command.as_str() {
            "reload" => Answer::Json(json!({ "ok": true, "generation": 3, "ms": 800 })),
            _ if request.arguments.last().is_some_and(|last| last == "2") => Answer::Json(json!({ "ok": false, "error": "range" })),
            _ => Answer::Json(json!({ "ok": true })),
        });
        let control = pipe.control(&control::SPEC);
        let sent = |changes: &[(EngineField, Option<EngineValue>)]| {
            let saved = set_in(&engine, &control, changes).unwrap();
            (pipe.requests(), saved.applied)
        };
        let done = Applied { running: true, applied: true, note: None };
        // This build cannot read the settings alone.
        assert_eq!(sent(&[(HideUid, Some(true.into()))]), (vec!["status".into(), "reload".into()], done.clone()));
        let volume = [(Volume, Some(0.35.into())), (Cloth, Some("stable".into())), (Squad, None)];
        let options = ["motion option volume 0.35", "motion option cloth stable", "motion option squad off"];
        assert_eq!(sent(&volume), (options.map(String::from).into(), done.clone()));
        assert_eq!(sent(&[(Stage, Some(false.into()))]), (vec!["motion off".into()], done.clone()));
        assert_eq!(sent(&[(Speed, Some(1.5.into())), (AudioOffset, None)]).0, ["motion option speed 1.5", "motion option audio_offset 0"]);
        // A key is only read with everything else.
        assert_eq!(sent(&[(PlayKey, Some(EngineValue::Key(Some("VK_F6".into()))))]).0, ["status", "reload"]);
        assert_eq!(sent(&[(MenuOnly, Some(true.into()))]).0, ["reload"]);
        let refused = sent(&[(CameraDistance, Some(2.0.into()))]).1;
        assert!(!refused.applied && refused.note.is_some());
        assert_eq!(settings::read(&engine).number(CameraDistance), 2.);

        let newer = FakePipe::serve(|request| match request.command.as_str() {
            "status" => Answer::Json(json!({ "ok": true, "ready": true, "generation": 3, "features": ["settings"] })),
            "settings" if request.arguments == ["camera"] => Answer::Json(json!({ "ok": true, "read": [],
                "failed": [{ "file": "mira-camera.ini", "line": 3, "problem": "unknown setting" }], "reload": false })),
            "settings" if request.arguments == ["match"] => Answer::Json(json!({ "ok": false, "error": "not_found" })),
            "settings" => Answer::Json(json!({ "ok": true, "read": request.arguments, "failed": [],
                "reload": request.arguments == ["media"] })),
            _ => Answer::Json(json!({ "ok": true })),
        });
        let control = newer.control(&control::SPEC);
        let sent = |changes: &[(EngineField, Option<EngineValue>)]| {
            let saved = set_in(&engine, &control, changes).unwrap();
            (newer.requests(), saved.applied)
        };
        // Only what changed is named, once.
        let changes = [(HideUid, None), (HideOutlines, Some(true.into())), (Budget, Some(false.into()))];
        assert_eq!(sent(&changes), (vec!["status".into(), "settings display video".into()], done.clone()));
        assert_eq!(sent(&[(OutlineWidth, Some(0.5.into())), (Bloom, Some("off".into()))]).0, ["status", "settings display game"]);
        assert_eq!(sent(&[(Videos, Some(false.into()))]).0, ["status", "settings media", "reload"]);
        assert!(sent(&[(Remap, Some(false.into()))]).1.note.is_some(), "a build without that part");
        let camera = hand_over(&control, Handover::Settings(vec![camera::FILE]));
        assert!(!camera.applied && camera.note.is_some_and(|note| note.contains("mira-camera.ini") && note.contains('3')));
        newer.requests();
        // The scripts are loaded for copies of characters.
        assert_eq!(sent(&[(HideUid, None), (Copies, Some("one".into()))]).0, ["reload"]);
        assert_eq!(sent(&[(Volume, Some(0.5.into()))]).0, ["motion option volume 0.5"]);

        let right = Spot { x: 0.5, ..Default::default() };
        let playing = FakePipe::serve(|request| match request.arguments.first().map(String::as_str) {
            Some("status") => Answer::Json(json!({ "ok": true, "phase": "playing", "places": [{ "dancer": 2, "x": 0.5, "y": 0, "z": 0, "turn": 0 }] })),
            _ => Answer::Json(json!({ "ok": true })),
        });
        let places = place_in(&engine, &playing.control(&control::SPEC), &[(2, Some(right)), (0, None)]).unwrap();
        assert_eq!(places, [Placed { dancer: 2, spot: right }]);
        assert_eq!(playing.requests(), ["motion status", "motion place 2 0.5 0 0 0", "motion status", "motion place 0 reset", "motion status"]);
        // Nothing plays, so it is for the next one.
        newer.requests();
        assert_eq!(place_in(&engine, &control, &[(1, Some(right))]).unwrap(), [Placed { dancer: 1, spot: right }]);
        assert_eq!(newer.requests(), ["motion status", "status", "settings stage"]);

        let on_dx12 = Engine { backend: Backend::Dx12, ..engine.clone() };
        let saved = set_in(&on_dx12, &control, &[(HideUid, Some(true.into()))]).unwrap();
        assert!(pipe.requests().is_empty() && saved.applied.note.is_some() && saved.settings.is_on(HideUid));
        let stopped = Control::with(&control::SPEC, folder.path(), Overrides { process: Some(None), ..Default::default() });
        assert_eq!(set_in(&engine, &stopped, &[(HideUid, None)]).unwrap().applied, Applied::default());
    }
}
