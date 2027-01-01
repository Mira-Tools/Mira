//! The engine of the importers in our build: its settings, its camera and movements, whether Mods still fit the game, what
//! they cost, how the game itself looks, and the running game. Settings are files and can be changed at any time; what asks
//! the game fails with the reason when it is not there.

use super::efmr::{Heard, heard};
use crate::{
    dialogs::{self, FileFilter, PickOptions},
    games::{
        endfield::{
            control_pipe::ControlStatus,
            efmr_live::{self, PerfCommand},
        },
        engine::{self, Engine, faces as written, game, matches as report, pipe, works as library},
        loader_hotkeys::{self, Chord},
    },
    overlay::mod_comparison,
    prelude::*,
    system::files,
};

pub use crate::games::{
    endfield::{
        efmr_live::{CompareState, Performance},
        efmr_names::ModNames,
        native_camera::{CameraAction, CameraFeature, CameraField, CameraSettings, CameraValue},
    },
    engine::{
        Applied, Backend, Saved,
        binds::{Bind, BindAction, BindScript, BindTarget},
        camera::{label as camera_label, standard_pad},
        faces::{COMMON as COMMON_EXPRESSIONS, Expressions, FaceKey, FaceMark, MOST_KEYS},
        game::{
            Company, FEATURE as GAME_FEATURE, GUESTS, GameLook, Guest, GuestState, LayerPart, LayerState, Outcome, Person, PersonSource,
            Widget, explain as explain_layer, guest_words, widget_label,
        },
        library::ModName,
        matches::{FORGET as FORGET_MATCHES, BoneTrust, MatchReport, MatchState, ModMatches},
        pipe::{Bones, CameraCommand, CameraState, Face, Guess, GuessBy, Phase, StageCommand, StageSet, StageState},
        settings::{EngineField, EngineFile, EngineProblem, EngineSettings, EngineValue, WidgetRule},
        support::Support,
        works::{Imported, Work},
    },
    mmd::{Placed, Spot},
};

/// The engine as it is installed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EngineStatus {
    /// The importer is in its folder.
    pub installed: bool,
    /// The program of the engine is where the game loads it from: in the importer's folder, or the add-on in the game's.
    pub loadable: bool,
    /// On Direct3D 12 nothing can be set before the game is known.
    pub located: bool,
    pub backend: Backend,
    /// What the build for the next start can do.
    pub support: Support,
    /// Where its settings are. On Direct3D 12 some are in the game's folder.
    pub folder: PathBuf,
}

impl EngineStatus {
    /// Whether the build for the next start does something for a setting.
    pub fn takes(&self, field: EngineField) -> bool {
        self.support.takes(field, self.backend)
    }
}

/// Nothing for a game without an importer.
pub fn status(game_id: &str) -> Option<EngineStatus> {
    let engine = Engine::of(game_id)?;
    Some(EngineStatus {
        installed: engine.is_installed(),
        loadable: engine.is_loadable(),
        located: engine.is_located(),
        backend: engine.backend,
        support: engine.support(),
        folder: engine.root,
    })
}

pub fn settings(game_id: &str) -> EngineSettings {
    Engine::of(game_id).map(|engine| engine::settings::read(&engine)).unwrap_or_default()
}

/// Changes settings, with or without the game. `None` goes back to the engine's own.
pub fn set(game_id: &str, changes: &[(EngineField, Option<EngineValue>)]) -> Result<Saved<EngineSettings>> {
    let keys: Vec<_> = changes.iter().map(|(field, _)| field.key()).collect();
    operation_log::run("settings:engine", json!({ "gameId": game_id, "keys": keys }), || engine::set(game_id, changes))
}

pub fn camera(game_id: &str) -> CameraSettings {
    Engine::of(game_id).map(|engine| engine::camera::read(&engine)).unwrap_or_default()
}

pub fn set_camera(game_id: &str, changes: &[(CameraField, CameraValue)]) -> Result<Saved<CameraSettings>> {
    let keys: Vec<_> = changes.iter().map(|(field, _)| field.name()).collect();
    operation_log::run("settings:engine-camera", json!({ "gameId": game_id, "keys": keys }), || {
        engine::set_camera(game_id, changes)
    })
}

/// How a key is shown, empty without one.
pub fn key_label(text: &str) -> String {
    if text.is_empty() || text == "off" { String::new() } else { loader_hotkeys::label_of(text) }
}

/// Whether the game runs, with our engine or without.
pub fn is_running(game_id: &str) -> bool {
    Engine::of(game_id).is_some_and(|engine| engine.control().is_running())
}

/// What the running game can do, by the `features` of its answer.
pub fn live(game_id: &str) -> Result<ControlStatus> {
    Ok(Engine::required(game_id)?.control().status()?)
}

/// Uses the free camera and answers with how it is then.
pub fn use_camera(game_id: &str, command: CameraCommand) -> Result<CameraState> {
    let work = || {
        pipe::camera(&Engine::required(game_id)?.control(), command).map_err(|error| {
            let key = format!("desktop.engine.camera.refused.{}", error.remote().unwrap_or_default());
            if crate::i18n::exists(&key) { Error::msg(t!(key)) } else { error.into() }
        })
    };
    if command == CameraCommand::State { work() } else { operation_log::run("engine:camera", command, work) }
}

/// Plays a work, or asks what plays, and answers with how it is then.
pub fn stage(game_id: &str, command: &StageCommand) -> Result<StageState> {
    let work = || Ok(pipe::stage(&Engine::required(game_id)?.control(), command)?);
    match command {
        StageCommand::State | StageCommand::List => work(),
        _ => operation_log::run("engine:motion", command, work),
    }
}

/// Puts a dancer, or the stage with 0, elsewhere, and answers with everybody who stands elsewhere then. Not in the log,
/// which a single drag would fill.
pub fn place(game_id: &str, dancer: u32, spot: Spot) -> Result<Vec<Placed>> {
    engine::place(game_id, &[(dancer, Some(spot))])
}

/// Puts dancers, and the stage as 0, back to where a performance has them.
pub fn reset_places(game_id: &str, dancers: &[u32]) -> Result<Vec<Placed>> {
    let moves: Vec<_> = dancers.iter().map(|dancer| (*dancer, None)).collect();
    operation_log::run("engine:reset-places", json!({ "gameId": game_id, "keys": dancers }), || engine::place(game_id, &moves))
}

/// The works as they are in their folder.
pub fn works(game_id: &str) -> Vec<Work> {
    Engine::of(game_id).map(|engine| library::works(&library::folder(&engine))).unwrap_or_default()
}

pub fn works_folder(game_id: &str) -> Option<PathBuf> {
    Engine::of(game_id).map(|engine| library::folder(&engine))
}

pub fn open_works_folder(game_id: &str) -> Result<()> {
    operation_log::run("engine:open-works", game_id, || {
        let folder = library::folder(&Engine::required(game_id)?);
        std::fs::create_dir_all(&folder)?;
        files::open_path(&folder)
    })
}

/// A running game that plays works lists them again.
fn works_changed(engine: &Engine) -> Applied {
    if library::are_watched(engine) { engine::reload_works(engine) } else { Applied::default() }
}

/// Copies folders with motions, or motions and music, into the library.
pub fn import_works(game_id: &str, sources: &[PathBuf]) -> Result<Saved<Imported>> {
    operation_log::run("engine:import-works", json!({ "gameId": game_id, "paths": sources }), || {
        let engine = Engine::required(game_id)?;
        let settings = library::import(&library::folder(&engine), sources)?;
        Ok(Saved { settings, applied: works_changed(&engine) })
    })
}

/// Lets the user pick a folder with works. Nothing when canceled.
pub fn pick_works_folder(game_id: &str) -> Result<Option<Saved<Imported>>> {
    let options = PickOptions { title: t!("desktop.engine.works.pickFolder"), ..Default::default() };
    dialogs::pick_folder(&options).map(|folder| import_works(game_id, &[folder])).transpose()
}

/// Lets the user pick motions and the music for them. Nothing when canceled.
pub fn pick_work_files(game_id: &str) -> Result<Option<Saved<Imported>>> {
    let extensions = ["vmd", "wav", "mp3", "m4a", "aac", "flac", "wma"].map(str::to_owned).into();
    let filters = vec![FileFilter { name: t!("desktop.engine.works.files"), extensions }];
    let options = PickOptions { title: t!("desktop.engine.works.pickFiles"), filters, ..Default::default() };
    let files = dialogs::pick_files(&options);
    if files.is_empty() { Ok(None) } else { import_works(game_id, &files).map(Some) }
}

pub fn rename_work(game_id: &str, id: &str, name: &str) -> Result<Applied> {
    operation_log::run("engine:rename-work", json!({ "gameId": game_id, "id": id, "name": name }), || {
        let engine = Engine::required(game_id)?;
        library::rename(&library::folder(&engine), id, name)?;
        Ok(works_changed(&engine))
    })
}

/// How many seconds the music is ahead of the motion.
pub fn set_work_offset(game_id: &str, id: &str, seconds: f64) -> Result<Applied> {
    operation_log::run("engine:work-offset", json!({ "gameId": game_id, "id": id }), || {
        let engine = Engine::required(game_id)?;
        library::set_offset(&library::folder(&engine), id, seconds)?;
        Ok(works_changed(&engine))
    })
}

/// Moves a work to the recycle bin.
pub fn remove_work(game_id: &str, id: &str) -> Result<Applied> {
    operation_log::run("engine:remove-work", json!({ "gameId": game_id, "id": id }), || {
        let engine = Engine::required(game_id)?;
        library::remove(&library::folder(&engine), id)?;
        Ok(works_changed(&engine))
    })
}

/// The faces on screen in the running game, with the shape keys it uses at the moment.
pub fn faces(game_id: &str) -> Result<Vec<Face>> {
    Ok(pipe::faces(&Engine::required(game_id)?.control())?)
}

/// Shows shape keys of a face by themselves, or gives the face back without any.
pub fn try_face(game_id: &str, face: &str, keys: &[FaceKey]) -> Result<()> {
    let keys: Vec<_> = keys.iter().map(|key| (key.number, key.weight)).collect();
    Ok(pipe::try_face(&Engine::required(game_id)?.control(), face, &keys)?)
}

/// What is written down for each face.
pub fn expressions(game_id: &str) -> Result<std::collections::BTreeMap<String, Expressions>> {
    written::read(&library::folder(&Engine::required(game_id)?))
}

/// Writes down what shows an expression.
pub fn set_expression(game_id: &str, face: &str, expression: &str, mark: &FaceMark) -> Result<Applied> {
    operation_log::run("engine:face", json!({ "gameId": game_id, "name": expression }), || {
        let engine = Engine::required(game_id)?;
        written::set(&library::folder(&engine), face, expression, mark)?;
        Ok(works_changed(&engine))
    })
}

/// How the running game itself looks: how far the engine got with its objects and what came of each setting.
pub fn game_look(game_id: &str) -> Heard<GameLook> {
    match Engine::of(game_id) {
        Some(engine) => heard(game::look(&engine.control(), |part| part != GUESTS)),
        None => Heard::Absent,
    }
}

/// Who is beside the player's character in the running game, with how far the engine got.
pub fn company(game_id: &str) -> Heard<GameLook> {
    match Engine::of(game_id) {
        Some(engine) => heard(game::look(&engine.control(), |part| part == GUESTS)),
        None => Heard::Absent,
    }
}

/// Who can come beside the player's character. The first answer takes the game some seconds.
pub fn people(game_id: &str) -> Result<Vec<Person>> {
    Ok(game::people(&Engine::required(game_id)?.control())?)
}

/// Sends everybody beside the player's character off, or has them come back.
pub fn send_guests_off(game_id: &str, away: bool) -> Result<()> {
    operation_log::run("engine:guests", json!({ "gameId": game_id, "away": away }), || {
        Ok(game::send_off(&Engine::required(game_id)?.control(), away)?)
    })
}

/// The controls of the game's interface that are on the screen now.
pub fn widgets(game_id: &str) -> Result<Vec<Widget>> {
    Ok(game::widgets(&Engine::required(game_id)?.control())?)
}

/// Shows or hides single controls of the game's interface whatever group they are in. `None` leaves one to its group.
pub fn set_widgets(game_id: &str, rules: &[(String, Option<WidgetRule>)]) -> Result<Saved<EngineSettings>> {
    operation_log::run("settings:engine-widgets", json!({ "gameId": game_id, "count": rules.len() }), || {
        engine::set_widgets(game_id, rules)
    })
}

/// Plays a line of a voice in the running game. False when there is none to play now.
pub fn test_voice(game_id: &str) -> Result<bool> {
    operation_log::run("engine:test-voice", game_id, || Ok(game::say_something(&Engine::required(game_id)?.control())?))
}

/// Has the engine try the game's objects again after the run before ended too early with them.
pub fn retry_game(game_id: &str) -> Result<Applied> {
    operation_log::run("engine:retry-game", game_id, || engine::retry_game(game_id))
}

/// How fast the running game is and what the engine, its Mods and its scripts take of each frame. The first question only
/// starts to measure.
pub fn performance(game_id: &str) -> Heard<Performance> {
    match Engine::of(game_id) {
        Some(engine) => heard(efmr_live::performance_if_free(&engine.control())),
        None => Heard::Absent,
    }
}

/// Measures the running game with its Mods and without them, which takes eight seconds with the game in front.
pub fn compare(game_id: &str) -> Result<Performance> {
    operation_log::run("engine:performance", PerfCommand::Compare, || {
        mod_comparison::run(&Engine::required(game_id)?.control())
    })
}

/// What the folders of the running game are called in the library.
pub fn mod_names(game_id: &str) -> ModNames {
    Engine::of(game_id).map(|engine| ModNames::new(&engine.root)).unwrap_or_default()
}

/// Whether the Mods of the running game still fit it.
pub fn matches(game_id: &str) -> Result<MatchReport> {
    report::read(&Engine::required(game_id)?)
}

/// Whether there is something to forget. A running game that has [`FORGET_MATCHES`] does it at once.
pub fn has_match_record(game_id: &str) -> bool {
    Engine::of(game_id).is_some_and(|engine| report::has_record(&engine))
}

/// Has the running game, or its next start, find out anew which Mods fit.
pub fn forget_matches(game_id: &str) -> Result<()> {
    operation_log::run("engine:forget-matches", game_id, || report::forget(&Engine::required(game_id)?))
}

/// Keys of the player's own for animation and script keys, and what they can be given to in the running game.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Binds {
    pub rows: Vec<BindRow>,
    /// Nothing without the running game.
    pub choices: Vec<BindChoice>,
    /// Why there are no choices.
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BindRow {
    pub bind: Bind,
    /// The Mod and what the key works on.
    pub title: String,
    pub key: String,
    pub script: BindScript,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BindChoice {
    pub title: String,
    pub file: String,
    pub target: BindTarget,
    /// A cycle can be stepped back.
    pub cycles: bool,
}

fn target_name(target: &BindTarget) -> String {
    match target {
        BindTarget::Track(Some(track)) => track.clone(),
        BindTarget::Track(None) => t!("desktop.engine.binds.firstTrack"),
        BindTarget::Section(section) => {
            let bare = section.get(..3).filter(|start| start.eq_ignore_ascii_case("key")).map(|_| &section[3..]);
            bare.filter(|name| !name.is_empty()).unwrap_or(section).to_owned()
        }
    }
}

pub fn binds(game_id: &str) -> Result<Binds> {
    let engine = Engine::required(game_id)?;
    let mods = engine::library::Library::new(&engine.root);
    let title = |file: &str, target: &BindTarget| format!("{} · {}", mods.title(file), target_name(target));
    let rows = engine::binds::read(&engine.root)?.into_iter().map(|bind| BindRow {
        title: title(&bind.file, &bind.target),
        key: key_label(&bind.key),
        script: engine::binds::script_of(&engine.root, &bind.file),
        bind,
    });
    let mut binds = Binds { rows: rows.collect(), ..Default::default() };
    let control = engine.control();
    if !control.is_running() {
        binds.note = Some(t!("desktop.engine.binds.notRunning"));
        return Ok(binds);
    }
    let asked = control.list().and_then(|listed| Ok((listed.list, pipe::hotkeys(&control)?)));
    match asked {
        Ok((list, keys)) => {
            let tracks = list.animations.into_iter().map(|track| {
                let target = BindTarget::Track(Some(track.name));
                BindChoice { title: title(&track.source, &target), file: track.source, target, cycles: false }
            });
            let keys = engine::keys::bindable(&keys).map(|(file, section, cycles)| {
                let target = BindTarget::Section(section);
                BindChoice { title: title(&file, &target), file, target, cycles }
            });
            binds.choices = tracks.chain(keys).collect();
        }
        Err(error) => binds.note = Some(error.to_string()),
    }
    Ok(binds)
}

fn bind_changed(game_id: &str, change: impl FnOnce(&Path) -> Result<()>) -> Result<Applied> {
    let engine = Engine::required(game_id)?;
    change(&engine.root)?;
    Ok(engine::reload(&engine))
}

pub fn add_bind(game_id: &str, chord: &Chord, choice: &BindChoice, action: BindAction) -> Result<Applied> {
    operation_log::run("engine:add-bind", json!({ "gameId": game_id, "key": chord.key }), || {
        let key = chord.engine_text()?;
        bind_changed(game_id, |root| engine::binds::add(root, &key, &choice.file, &choice.target, action))
    })
}

pub fn set_bind_key(game_id: &str, id: &str, chord: &Chord) -> Result<Applied> {
    operation_log::run("engine:set-bind", json!({ "gameId": game_id, "id": id, "key": chord.key }), || {
        let key = chord.engine_text()?;
        bind_changed(game_id, |root| engine::binds::set_key(root, id, &key))
    })
}

pub fn remove_bind(game_id: &str, id: &str) -> Result<Applied> {
    operation_log::run("engine:remove-bind", json!({ "gameId": game_id, "id": id }), || {
        bind_changed(game_id, |root| engine::binds::remove(root, id))
    })
}
