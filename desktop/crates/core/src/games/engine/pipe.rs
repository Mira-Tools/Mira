//! The commands of the engine's control channel beyond the controls of Mods: the camera, movements, matches and keys.
//! `control.md`, `camera.md`, `motion.md` and `match.md` of `native/xxmi-runtime/qaqr/docs` describe them.

use std::collections::BTreeMap;

use super::{
    control::SPEC,
    said,
    settings::EngineField,
};
use crate::{
    games::endfield::{
        control_pipe::{Connection, Control, ControlError, ControlStatus, Failure},
        efmr_control_list::ScriptKey,
        native_camera::CameraValue,
    },
    games::mmd::{Placed, Spot},
    prelude::*,
    support::js,
};

pub type Answer<T> = std::result::Result<T, ControlError>;

/// How often a list that changes while it is read is begun again.
const TRIES: usize = 3;

fn number(value: f64) -> String {
    js::number((value * 1000.).round() / 1000.)
}

fn done(connection: &mut Connection, command: &str, words: &[&str]) -> Answer<()> {
    connection.request(command, words)?.accepted(&SPEC).map(drop)
}

/// The free camera in the running game.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CameraState {
    /// It has its file and is not switched off there.
    pub enabled: bool,
    /// The game's own camera is understood.
    pub ready: bool,
    pub on: bool,
    /// It stays where it is while the character is played.
    pub held: bool,
    pub playing: bool,
    /// Metres and degrees from the game's camera.
    pub away: f64,
    pub turned: f64,
    /// Vertical degrees.
    pub fov: f64,
    /// It looks where the game draws nothing.
    pub beyond: bool,
    pub keyframes: u32,
    /// The characters on screen stand still in one pose.
    pub pose: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CameraCommand {
    State,
    On,
    Off,
    Hold,
    Resume,
    Reset,
    AddKeyframe,
    PlayKeyframes,
    ClearKeyframes,
    SaveKeyframes,
    LoadKeyframes,
    Shot,
    /// A quarter of the way around the character.
    Around,
    /// Keeps the characters on screen in their pose, or lets them go on.
    Pose(bool),
}

/// Answers with the state after the command.
pub fn camera(control: &Control, command: CameraCommand) -> Answer<CameraState> {
    let words: &[&str] = match command {
        CameraCommand::State => &[],
        CameraCommand::On => &["on"],
        CameraCommand::Off => &["off"],
        CameraCommand::Hold => &["hold"],
        CameraCommand::Resume => &["resume"],
        CameraCommand::Reset => &["reset"],
        CameraCommand::AddKeyframe => &["path", "add"],
        CameraCommand::PlayKeyframes => &["path", "play"],
        CameraCommand::ClearKeyframes => &["path", "clear"],
        CameraCommand::SaveKeyframes => &["path", "save"],
        CameraCommand::LoadKeyframes => &["path", "load"],
        CameraCommand::Shot => &["shot"],
        CameraCommand::Around => &["around"],
        CameraCommand::Pose(true) => &["pose", "hold"],
        CameraCommand::Pose(false) => &["pose", "release"],
    };
    control.session(|connection| {
        if !words.is_empty() {
            done(connection, "camera", words)?;
        }
        connection.request("camera", &[])?.read(&SPEC)
    })
}

/// The field of view the settings name, until they are read again.
pub(super) fn set_lens(control: &Control, fov: &CameraValue) -> Answer<()> {
    control.session(|connection| done(connection, "camera", &["fov", &fov.text()]))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    #[default]
    Idle,
    Loading,
    /// For a character whose skeleton is known.
    Waiting,
    Playing,
    Paused,
}

/// A work as the running game lists it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct StageSet {
    pub index: u32,
    /// The name of its folder.
    pub id: String,
    pub name: String,
    pub dancers: u32,
    pub camera: bool,
    pub music: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct StageState {
    pub enabled: bool,
    /// The number of the list, which a play command names.
    pub library: u32,
    pub phase: Phase,
    /// The work that plays or played last, below zero for none.
    pub current: i64,
    pub time: f64,
    pub length: f64,
    #[serde(rename = "loop")]
    pub repeats: bool,
    pub dancing: u32,
    /// Bone tables seen since the start. None means that the game fills them in an unknown way.
    pub tables: u64,
    /// Characters whose skeleton is known, and meshes that are none.
    pub rigs: u32,
    pub refused: u32,
    /// Why the last one did not begin, for the player.
    pub problem: Option<String>,
    /// Who was put elsewhere. Nothing for a build that puts nobody anywhere.
    pub places: Option<Vec<Placed>>,
    /// Only in the answer to `List`.
    pub sets: Option<Vec<StageSet>>,
}

impl StageState {
    /// Something plays or is about to.
    pub fn is_busy(&self) -> bool {
        self.phase != Phase::Idle
    }

    pub fn work(&self) -> Option<u32> {
        u32::try_from(self.current).ok()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StageCommand {
    State,
    /// The state with the works.
    List,
    /// The work of this folder.
    Play(String),
    Stop,
    Pause,
    Resume,
    Seek(f64),
    Loop(bool),
    /// The next character on screen takes the first part.
    LeadNext,
}

fn stage_state(connection: &mut Connection, words: &[&str]) -> Answer<StageState> {
    let mut state: StageState = connection.request("motion", words)?.read(&SPEC)?;
    state.problem = state.problem.take().map(|problem| said::movement(&problem));
    Ok(state)
}

/// Answers with the state after the command.
pub fn stage(control: &Control, command: &StageCommand) -> Answer<StageState> {
    control.session(|connection| {
        let place;
        let words: &[&str] = match command {
            StageCommand::State => return stage_state(connection, &["status"]),
            StageCommand::List => return stage_state(connection, &[]),
            StageCommand::Play(id) => {
                play(connection, id)?;
                return stage_state(connection, &["status"]);
            }
            StageCommand::Stop => &["stop"],
            StageCommand::Pause => &["pause"],
            StageCommand::Resume => &["resume"],
            StageCommand::Seek(seconds) => {
                place = number(seconds.max(0.));
                &["seek", &place]
            }
            StageCommand::Loop(true) => &["loop", "on"],
            StageCommand::Loop(false) => &["loop", "off"],
            StageCommand::LeadNext => &["lead", "next"],
        };
        done(connection, "motion", words)?;
        stage_state(connection, &["status"])
    })
}

/// Puts a dancer, or the stage with 0, elsewhere or back. The engine writes it down itself.
pub(super) fn place(control: &Control, dancer: u32, spot: Option<Spot>) -> Answer<StageState> {
    let words = Spot::command(dancer, spot);
    control.session(|connection| {
        done(connection, "motion", &words.iter().map(String::as_str).collect::<Vec<_>>())?;
        stage_state(connection, &["status"])
    })
}

/// The indices belong to the newest list, which another tool or a reload may have made meanwhile.
fn play(connection: &mut Connection, id: &str) -> Answer<()> {
    let missing = || SPEC.error(Failure::Remote { error: "not_found".into(), reason: None, detail: None });
    let mut last = missing();
    for _ in 0..TRIES {
        let state = stage_state(connection, &[])?;
        let set = state.sets.iter().flatten().find(|set| set.id.eq_ignore_ascii_case(id)).ok_or_else(missing)?;
        match done(connection, "motion", &["play", &state.library.to_string(), &set.index.to_string()]) {
            Err(error) if error.remote() == Some("stale") => last = error,
            answer => return answer,
        }
    }
    Err(last)
}

/// Changes options of the movements without reading the files again.
pub(super) fn set_movement(control: &Control, changes: &[(EngineField, String)]) -> Answer<()> {
    control.session(|connection| {
        changes.iter().try_for_each(|(field, value)| match field {
            EngineField::Stage => done(connection, "motion", &[value]),
            field => done(connection, "motion", &["option", field.key(), value]),
        })
    })
}

/// Who says which keys show an expression.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GuessBy {
    #[default]
    Guess,
    /// A tool confirmed the guess, or took it out.
    Accepted,
    Rejected,
    /// The player, in `faces.ini`.
    File,
}

/// What the engine found out about an expression of a face by itself.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Guess {
    /// As motions call it.
    pub expression: String,
    /// 0 to 1.
    pub confidence: f64,
    /// Performances show it.
    pub used: bool,
    pub by: GuessBy,
    pub keys: BTreeMap<u32, f64>,
}

/// A face on screen and the shape keys the game uses on it at the moment.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Face {
    /// Names it in `faces.ini`.
    pub face: String,
    pub keys: u32,
    /// Weights by the number of their key.
    pub weights: BTreeMap<u32, f64>,
    /// Nothing before the face was looked at, which happens during a dance with expressions, and in older builds.
    pub guesses: Option<Vec<Guess>>,
    /// Why nothing was found out, in English.
    pub problem: Option<String>,
}

/// The first question only starts the watch, so a second one follows a moment later.
pub fn faces(control: &Control) -> Answer<Vec<Face>> {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Reply {
        faces: Vec<Face>,
    }
    let ask = || control.call::<Reply>("motion", &["faces"]);
    let first = ask()?.faces;
    if !first.is_empty() {
        return Ok(first);
    }
    std::thread::sleep(std::time::Duration::from_millis(250));
    Ok(ask()?.faces)
}

/// Shows shape keys of a face by themselves, or ends that without any.
pub fn try_face(control: &Control, face: &str, keys: &[(u32, f64)]) -> Answer<()> {
    control.session(|connection| {
        done(connection, "motion", &["face", "off"])?;
        keys.iter().try_for_each(|(key, weight)| done(connection, "motion", &["face", face, &key.to_string(), &number(*weight)]))
    })
}

/// How the bone counts of scripts compare with meshes they still match.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bones {
    pub agree: u32,
    pub compared: u32,
    pub usable: bool,
}

/// The matches of one script.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ScriptMatches {
    pub index: u32,
    /// From the engine's folder. Nothing for one outside of it.
    pub path: Option<String>,
    pub meshes: u32,
    pub mesh_hits: u32,
    pub remapped: u32,
    pub suspected: u32,
    pub textures: u32,
    pub texture_hits: u32,
    /// Why the last of the suspected ones was left alone.
    pub doubt: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Matches {
    pub generation: u32,
    /// Sections may go by new hashes.
    pub remap: bool,
    /// Why meshes are not looked for at all.
    pub disabled: Option<String>,
    pub bones: Bones,
    pub scripts: Vec<ScriptMatches>,
    next: Option<u32>,
}

/// Every script that names something of the game, all pages in one connection.
pub fn matches(control: &Control) -> Answer<Matches> {
    let read = |connection: &mut Connection| -> Answer<Matches> {
        let mut all: Matches = connection.request("matches", &[])?.read(&SPEC)?;
        let mut from = 0;
        while let Some(next) = all.next {
            if next <= from {
                return Err(SPEC.error(Failure::Protocol));
            }
            from = next;
            let words = [all.generation.to_string(), next.to_string()];
            let page: Matches = connection.request("matches", &[&words[0], &words[1]])?.read(&SPEC)?;
            all.scripts.extend(page.scripts);
            all.next = page.next;
        }
        Ok(all)
    };
    control.session(|connection| {
        let mut answer = read(connection);
        for _ in 1..TRIES {
            if !answer.as_ref().is_err_and(|error| error.remote() == Some("stale")) {
                break;
            }
            answer = read(connection);
        }
        answer
    })
}

/// Forgets what was found out about new hashes and looks again, in a build that can.
pub fn forget_matches(control: &Control) -> Answer<()> {
    control.session(|connection| done(connection, "matches", &["forget"]))
}

/// A settings file the engine did not take.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct RefusedFile {
    pub file: String,
    /// From 1.
    pub line: Option<u32>,
    /// In English, for the log.
    pub problem: String,
}

/// What came of reading the settings again.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ReadSettings {
    pub failed: Vec<RefusedFile>,
    /// Something only takes effect once the scripts are loaded again as well.
    pub reload: bool,
}

/// Has the engine read these of its settings files again without the scripts. Nothing in a build that reads them only
/// together.
pub(super) fn read_settings(control: &Control, files: &[&str]) -> Answer<Option<ReadSettings>> {
    let modules: Vec<&str> =
        files.iter().map(|file| file.trim_start_matches("mira-").trim_end_matches(".ini")).collect();
    control.session(|connection| {
        let status: ControlStatus = connection.request("status", &[])?.read(&SPEC)?;
        if !status.features.iter().flatten().any(|feature| feature == "settings") {
            return Ok(None);
        }
        connection.request("settings", &modules)?.read(&SPEC).map(Some)
    })
}

/// What has a key instead of one of the runtime's own: a script's key, or another of its own.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Winner {
    pub row: Option<String>,
    pub key: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OwnKey {
    pub id: String,
    /// `off` without one.
    pub key: String,
    pub disabled_by: Option<Winner>,
}

/// Every key of the running game.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LiveKeys {
    pub menu_only: bool,
    pub files: Vec<String>,
    pub keys: Vec<ScriptKey>,
    pub shortcuts: Vec<OwnKey>,
}

impl LiveKeys {
    pub fn file_of(&self, key: &ScriptKey) -> Option<&str> {
        self.files.get(key.file?).map(String::as_str)
    }
}

pub fn hotkeys(control: &Control) -> Answer<LiveKeys> {
    control.call("hotkeys", &[])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::endfield::control_pipe::tests::{Answer as Reply, FakePipe};

    #[test]
    fn a_work_is_played_from_the_newest_list() {
        let mut library = 6;
        let pipe = FakePipe::serve(move |request| {
            let words: Vec<&str> = request.arguments.iter().map(String::as_str).collect();
            Reply::Json(match words[..] {
                ["play", given, index] if given == library.to_string() => json!({ "ok": index == "1", "error": "not_found" }),
                ["play", ..] => json!({ "ok": false, "error": "stale" }),
                [] => {
                    // The folder was read again right after the first list.
                    let listed = library;
                    library = 7;
                    json!({ "ok": true, "enabled": true, "library": listed, "phase": "idle", "current": -1,
                        "sets": [{ "index": 0, "id": "A", "name": "a" }, { "index": 1, "id": "极乐", "name": "极乐净土", "dancers": 2 }] })
                }
                ["status"] => json!({ "ok": true, "phase": "loading", "current": 1, "loop": true, "problem": null }),
                _ => json!({ "ok": true }),
            })
        });
        let control = pipe.control(&SPEC);
        let state = stage(&control, &StageCommand::Play("极乐".into())).unwrap();
        assert_eq!((state.phase, state.work(), state.repeats, state.is_busy()), (Phase::Loading, Some(1), true, true));
        assert_eq!(pipe.requests(), ["motion", "motion play 6 1", "motion", "motion play 7 1", "motion status"]);
        assert_eq!(stage(&control, &StageCommand::Play("gone".into())).unwrap_err().remote(), Some("not_found"));
        pipe.requests();
        stage(&control, &StageCommand::Seek(12.34567)).unwrap();
        assert_eq!(pipe.requests(), ["motion seek 12.346", "motion status"]);
    }

    #[test]
    fn matches_are_read_page_by_page_and_again_after_a_reload() {
        let mut reloaded = false;
        let pipe = FakePipe::serve(move |request| {
            let words: Vec<&str> = request.arguments.iter().map(String::as_str).collect();
            let generation = if reloaded { 3 } else { 2 };
            let page = |index: u32, next: Value| {
                json!({ "ok": true, "generation": generation, "remap": true, "disabled": null,
                    "bones": { "agree": 1, "compared": 4, "usable": true }, "next": next,
                    "scripts": [{ "index": index, "path": format!("Mods\\{index}\\mod.ini"), "meshes": 4, "meshHits": 3, "suspected": 1, "doubt": "bones" }] })
            };
            Reply::Json(match words[..] {
                [] => page(0, json!(512)),
                ["2", _] => {
                    reloaded = true;
                    json!({ "ok": false, "error": "stale" })
                }
                ["3", "512"] => page(512, Value::Null),
                _ => json!({ "ok": false, "error": "range" }),
            })
        });
        let all = matches(&pipe.control(&SPEC)).unwrap();
        assert_eq!((all.generation, all.scripts.len(), all.bones.compared), (3, 2, 4));
        assert_eq!((all.scripts[1].path.as_deref(), all.scripts[1].doubt.as_deref()), (Some("Mods\\512\\mod.ini"), Some("bones")));
        assert_eq!(pipe.requests(), ["matches", "matches 2 512", "matches", "matches 3 512"]);
    }

    #[test]
    fn a_shape_key_is_tried_alone() {
        let mut asked = 0;
        let pipe = FakePipe::serve(move |request| {
            asked += u32::from(request.arguments == ["faces"]);
            Reply::Json(match asked {
                0 | 1 => json!({ "ok": true, "faces": [] }),
                _ => json!({ "ok": true, "faces": [{ "face": "0123456789abcdef", "keys": 52, "weights": { "3": 0.5, "12": 1 },
                    "guesses": [{ "expression": "まばたき", "confidence": 0.97, "used": true, "by": "guess", "keys": { "3": 1, "4": 1 } }],
                    "problem": null }] }),
            })
        });
        let control = pipe.control(&SPEC);
        let faces = faces(&control).unwrap();
        assert_eq!((faces.len(), faces[0].keys, faces[0].weights[&12]), (1, 52, 1.));
        let guess = &faces[0].guesses.as_ref().unwrap()[0];
        assert_eq!((guess.by, guess.used, guess.keys[&4]), (GuessBy::Guess, true, 1.));
        pipe.requests();
        try_face(&control, &faces[0].face, &[(3, 0.8), (4, 1.)]).unwrap();
        try_face(&control, &faces[0].face, &[]).unwrap();
        let both = ["motion face 0123456789abcdef 3 0.8", "motion face 0123456789abcdef 4 1"];
        assert_eq!(pipe.requests(), ["motion face off", both[0], both[1], "motion face off"]);
    }
}
