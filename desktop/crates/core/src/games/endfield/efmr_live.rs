//! What the running EFMR can do beside the controls of Mods: performances, switching Mods for this run, parts of the
//! game's interface, and how fast it runs (`native/efmr/docs/control.md`). An older one refuses a command it does not
//! know, which [`is_missing`] tells.

use std::time::{Duration, Instant};

use serde::de::{DeserializeOwned, IgnoredAny};

use super::{
    control_pipe::{Connection, Control, ControlError, Failure, ReloadReply},
    efmr_said as said,
};
pub use crate::games::mmd::{Placed, Spot};
use crate::{games::mmd::MotionSet, prelude::*, support::js};

pub type Answer<T> = std::result::Result<T, ControlError>;

/// The running EFMR is from before the command.
pub fn is_missing(error: &ControlError) -> bool {
    error.remote() == Some("unknown_command")
}

fn ask<T: DeserializeOwned>(control: &Control, connection: &mut Connection, words: &[&str]) -> Answer<T> {
    connection.request(words[0], &words[1..])?.read(control.spec)
}

fn done(control: &Control, connection: &mut Connection, words: &[&str]) -> Answer<()> {
    ask::<IgnoredAny>(control, connection, words).map(drop)
}

/// Several numbers in one word.
fn numbers(numbers: &[u32]) -> String {
    numbers.iter().map(u32::to_string).collect::<Vec<_>>().join(",")
}

// ---- Performances ----

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    #[default]
    Idle,
    /// The files are being read.
    Loading,
    Playing,
    Paused,
}

/// Somebody who dances now.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Dancer {
    /// From 1, which is the character the player moves.
    #[serde(rename = "dancer")]
    pub number: u32,
    /// The name of its model in the game's files.
    pub name: String,
    /// A copy of somebody who is not in the squad.
    pub stand_in: bool,
}

/// The works and what plays of them.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Motion {
    /// The number of this list, which a change of the folder raises.
    pub library: u32,
    pub phase: Phase,
    pub current: Option<u32>,
    pub time: f64,
    pub length: f64,
    #[serde(rename = "loop")]
    pub repeats: bool,
    /// Why the last work did not play.
    pub problem: Option<String>,
    pub sets: Vec<MotionSet>,
    /// Who dances. Nobody while nothing plays.
    pub cast: Vec<Dancer>,
    /// Who was put elsewhere. Nothing for an EFMR that puts nobody anywhere.
    pub places: Option<Vec<Placed>>,
}

impl Motion {
    fn told(mut self) -> Self {
        self.problem = self.problem.take().filter(|problem| !problem.is_empty()).map(|problem| said::movement(&problem));
        self
    }

    pub fn place(&self, dancer: u32) -> Spot {
        self.places.iter().flatten().find(|placed| placed.dancer == dancer).map(|placed| placed.spot).unwrap_or_default()
    }

    /// The work before or after the current one, around the ends. The first or last one when nothing was played.
    pub fn neighbour(&self, step: i32) -> Option<u32> {
        let count = self.sets.len() as i32;
        let place = self.current.map_or(if step > 0 { -1 } else { 0 }, |current| current as i32);
        (count > 0).then(|| (place + step).rem_euclid(count) as u32)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MotionCommand {
    /// A work of the list with this number.
    Play { library: u32, set: u32 },
    Pause,
    Resume,
    Stop,
    /// Seconds from the start.
    Seek(f64),
    Repeat(bool),
    /// Puts a dancer, or the stage with 0, elsewhere. EFMR remembers it.
    Place { dancer: u32, spot: Spot },
    ResetPlace(u32),
}

pub fn motion(control: &Control) -> Answer<Motion> {
    control.call("motion", &[]).map(Motion::told)
}

/// Nothing while another request has the pipe.
pub fn motion_if_free(control: &Control) -> Answer<Option<Motion>> {
    Ok(control.call_if_free("motion", &[])?.map(Motion::told))
}

/// Answers with how it is after the command.
pub fn play(control: &Control, command: MotionCommand) -> Answer<Motion> {
    let words: Vec<String> = match command {
        MotionCommand::Play { library, set } => vec!["play".into(), library.to_string(), set.to_string()],
        MotionCommand::Pause => vec!["pause".into()],
        MotionCommand::Resume => vec!["resume".into()],
        MotionCommand::Stop => vec!["stop".into()],
        MotionCommand::Seek(seconds) => vec!["seek".into(), js::number((seconds.max(0.) * 100.).round() / 100.)],
        MotionCommand::Repeat(on) => vec!["loop".into(), if on { "on" } else { "off" }.into()],
        MotionCommand::Place { dancer, spot } => Spot::command(dancer, Some(spot)),
        MotionCommand::ResetPlace(dancer) => Spot::command(dancer, None),
    };
    let words: Vec<&str> = std::iter::once("motion").chain(words.iter().map(String::as_str)).collect();
    control
        .session(|connection| {
            done(control, connection, &words)?;
            ask(control, connection, &["motion"])
        })
        .map(Motion::told)
}

/// Has the game read the settings of performances and their folder again. The scripts stay, and so does what plays. It
/// answers before the folder is read. An EFMR from before this takes it for a mistake.
pub fn reload_motion(control: &Control) -> Answer<()> {
    control.session(|connection| done(control, connection, &["motion", "reload"]))
}

/// The running EFMR knows the command and not this use of it.
pub fn is_unread(error: &ControlError) -> bool {
    is_missing(error) || error.remote() == Some("malformed")
}

// ---- Mods of this run ----

/// A folder with scripts the game has loaded, or left out for this run.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Pack {
    pub index: u32,
    /// Relative to EFMR's folder.
    pub path: String,
    pub enabled: bool,
    /// Its keys answer.
    pub keys: bool,
    /// It was made for EFMR.
    pub native: bool,
    pub scripts: u32,
    /// How many keys it has. None are counted while it is off.
    pub bindings: u32,
    /// The packs that would lose something without this one.
    pub required_by: Vec<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Packs {
    pub generation: u32,
    pub packs: Vec<Pack>,
}

/// A pack that needs something of one that was to go.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Need {
    pub index: u32,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Switched {
    /// The scripts are loaded again. `failures` of them have faults.
    Done { failures: u64 },
    /// Nothing changed, because these packs would break.
    Needed(Vec<Need>),
}

impl Packs {
    /// The packs and every other enabled one that needs something of them, however many steps away.
    pub fn with_dependents(&self, packs: &[u32]) -> Vec<u32> {
        let mut all = packs.to_vec();
        let mut next = 0;
        while next < all.len() {
            let pack = self.packs.iter().find(|pack| pack.index == all[next]);
            for user in pack.into_iter().flat_map(|pack| &pack.required_by) {
                let is_on = self.packs.iter().any(|pack| pack.index == *user && pack.enabled);
                if is_on && !all.contains(user) {
                    all.push(*user);
                }
            }
            next += 1;
        }
        all
    }
}

pub fn packs(control: &Control) -> Answer<Packs> {
    control.call("pack", &[])
}

/// Packs of one request, of which a line takes no more.
const PACKS: usize = 120;

/// Leaves packs out of this run or takes them in again, and lists them anew. Nothing is written to the disk.
pub fn switch_packs(control: &Control, generation: u32, packs: &[u32], on: bool) -> Answer<(Switched, Packs)> {
    let verb = if on { "enable" } else { "disable" };
    control.session(|connection| {
        let (mut generation, mut failures) = (generation, 0);
        for part in packs.chunks(PACKS) {
            let reply = connection.request("pack", &[verb, &generation.to_string(), &numbers(part)])?;
            if reply.field::<String>("error").as_deref() == Some("required") {
                let needed = reply.field("requiredBy").unwrap_or_default();
                return Ok((Switched::Needed(needed), ask(control, connection, &["pack"])?));
            }
            let reply: ReloadReply = reply.read(control.spec)?;
            generation = reply.generation.unwrap_or(generation);
            failures = reply.failures;
        }
        Ok((Switched::Done { failures }, ask(control, connection, &["pack"])?))
    })
}

/// Whether the keys of packs answer in this run.
pub fn answer_keys(control: &Control, generation: u32, packs: &[u32], on: bool) -> Answer<Packs> {
    control.session(|connection| {
        let mut generation = generation;
        for part in packs.chunks(PACKS) {
            let words = ["keys", if on { "on" } else { "off" }, &generation.to_string(), &numbers(part)];
            let reply: ReloadReply = connection.request("pack", &words)?.read(control.spec)?;
            generation = reply.generation.unwrap_or(generation);
        }
        ask(control, connection, &["pack"])
    })
}

// ---- The game's interface ----

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LayersState {
    /// The game has not answered yet, which it does only in front.
    #[default]
    Connecting,
    /// This version of the game lacks something.
    Unavailable,
    Ready,
}

/// A canvas of the game's interface, or a group in one.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Layer {
    /// Of this one object. A page the game builds anew has others.
    pub id: u32,
    /// The canvas it is in. Nothing for one that stands alone.
    pub parent: Option<u32>,
    /// What the game calls it.
    pub name: String,
    pub canvas: bool,
    /// It hangs in the scene instead of on the screen.
    pub world: bool,
    /// Hidden from here. What the game hides itself is not told.
    pub hidden: bool,
}

impl Layer {
    /// The name without what the engine adds to a copy.
    pub fn label(&self) -> &str {
        let name = self.name.trim();
        let name = name.strip_suffix("(Clone)").unwrap_or(name).trim_end();
        if name.is_empty() { &self.name } else { name }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Layers {
    pub state: LayersState,
    /// The game has no more than these.
    pub complete: bool,
    /// Those in front come first, and groups follow their canvas.
    pub layers: Vec<Layer>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LayerChange {
    Hide(Vec<u32>),
    Show(Vec<u32>),
    ShowAll,
}

/// Takes the game a moment, so it is no question for a loop once there is an answer.
pub fn layers(control: &Control) -> Answer<Layers> {
    control.call("layers", &[])
}

pub fn change_layers(control: &Control, change: &LayerChange) -> Answer<()> {
    let (verb, layers) = match change {
        LayerChange::Hide(layers) => ("hide", numbers(layers)),
        LayerChange::Show(layers) => ("show", numbers(layers)),
        LayerChange::ShowAll => ("show", "all".to_owned()),
    };
    control.session(|connection| done(control, connection, &["layers", verb, &layers]))
}

// ---- How fast it runs ----

/// Milliseconds of the game's own frames and the rates that follow from them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct FrameTimes {
    pub frames: u32,
    pub average: f64,
    pub median: f64,
    pub p99: f64,
    pub fps: f64,
    /// Of the slowest hundredth of the frames.
    pub low1: f64,
}

/// The last frame that took much longer than the others.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Hitch {
    pub ms: f64,
    /// Seconds since then.
    pub ago: f64,
}

/// A number that is nothing where the runtime does not know it.
fn or_zero<'de, D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<f64, D::Error> {
    Ok(Option::deserialize(deserializer)?.unwrap_or_default())
}

/// MiB of graphics memory, all 0 where it is not read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct VideoMemory {
    #[serde(deserialize_with = "or_zero")]
    pub usage: f64,
    /// What Windows grants the game at the moment.
    #[serde(deserialize_with = "or_zero")]
    pub budget: f64,
    /// What files of Mods take, where the runtime tells.
    #[serde(deserialize_with = "or_zero")]
    pub mods: f64,
}

/// What Mods take of each frame on the processor.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Load {
    /// The pack. Nothing for all of them together.
    pub path: String,
    pub ms: f64,
    pub draws: f64,
}

/// A script file by the time its commands take, whoever calls them.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ScriptLoad {
    pub path: String,
    pub ms: f64,
}

/// What a part of the runtime's work takes of each frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct StageLoad {
    pub ms: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CompareState {
    #[default]
    Idle,
    Running,
    Done,
    Stopped,
}

/// The same scene with the Mods and without them.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Comparison {
    pub state: CompareState,
    /// Seconds left of the half that is measured.
    pub remaining: f64,
    /// Why it was stopped: `unfocused`, `cancelled`, `switched` or `reload`.
    pub reason: Option<String>,
    pub shown: Option<FrameTimes>,
    pub hidden: Option<FrameTimes>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Performance {
    /// The small panel shows in the game.
    pub panel: bool,
    /// Every Mod is hidden.
    pub hidden: bool,
    /// Without frames in the first answer, which starts the measurement. It goes on for ten seconds after each.
    #[serde(flatten)]
    pub times: FrameTimes,
    pub hitch: Option<Hitch>,
    pub memory: VideoMemory,
    pub mods: Load,
    /// At most 32, the most expensive first.
    pub packs: Vec<Load>,
    /// The same of script files. Only the engine of the importers has these two.
    pub scripts: Vec<ScriptLoad>,
    pub stages: std::collections::BTreeMap<String, StageLoad>,
    pub compare: Comparison,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PerfCommand {
    Show,
    Hide,
    /// Takes seven seconds and works only with the game in front.
    Compare,
    Cancel,
}

pub fn performance(control: &Control) -> Answer<Performance> {
    control.call("perf", &[])
}

/// Nothing while another request has the pipe.
pub fn performance_if_free(control: &Control) -> Answer<Option<Performance>> {
    control.call_if_free("perf", &[])
}

pub fn measure(control: &Control, command: PerfCommand) -> Answer<Performance> {
    let word = match command {
        PerfCommand::Show => "show",
        PerfCommand::Hide => "hide",
        PerfCommand::Compare => "compare",
        PerfCommand::Cancel => "cancel",
    };
    control.call("perf", &[word])
}

// ---- Voices, the login and dashes ----

/// A pack of voices as the game has read it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LoadedPack {
    pub file: String,
    /// The game uses it, and has looked for its lines.
    pub enabled: bool,
    /// The lines this version of the game knows. None until it was asked.
    pub recognised: u32,
    /// Why none of it can be used.
    pub error: Option<String>,
    /// Why some lines stay as the game has them.
    pub problems: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Voices {
    pub state: Standing,
    /// The language of shouts in a fight.
    pub short_lines: Standing,
    pub packs: Vec<LoadedPack>,
}

impl Voices {
    fn told(mut self) -> Self {
        for pack in &mut self.packs {
            pack.error = pack.error.take().map(|error| said::voices(&error));
        }
        self
    }
}

/// Whether something can be done in this game.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Standing {
    Off,
    /// This version of the game lacks something.
    Unavailable,
    /// It works, or will once the game is that far.
    #[default]
    #[serde(other)]
    Fine,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Login {
    pub state: Standing,
    /// Who was chosen when the game read the settings.
    pub character: String,
    /// Why the administrator stays.
    pub problem: Option<String>,
    /// Those whose models this computer has.
    pub characters: Vec<String>,
    /// Who the movements belong to. Nobody until they have been looked up.
    pub motions_of: Option<String>,
    pub motions: Vec<String>,
}

impl Login {
    fn told(mut self) -> Self {
        self.problem = self.problem.take().map(|problem| said::login(&problem));
        self
    }
}

/// Whether the dash of somebody can go on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DashSupport {
    /// There is no special dash.
    None,
    /// The game repeats it by itself.
    Looping,
    /// It has to be seen once before anything can be said.
    #[default]
    Unseen,
    No,
    /// It can, but nobody has looked at it. The settings have to name them.
    Untested,
    Verified,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Dasher {
    pub name: String,
    pub support: DashSupport,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Dash {
    pub state: Standing,
    /// The squad, and others who have dashed in this run.
    pub characters: Vec<Dasher>,
}

/// The layout of phones in the running game.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct PhoneLayout {
    pub state: Standing,
    /// What this version of the game lacks. It can do without some of it.
    pub missing: Option<String>,
}

/// Nothing inside for an EFMR without that layout.
pub fn phone_if_free(control: &Control) -> Answer<Option<Option<PhoneLayout>>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Reply {
        phone_layout: Option<PhoneLayout>,
    }
    Ok(control.call_if_free::<Reply>("hotkeys", &[])?.map(|reply| reply.phone_layout))
}

/// What the running game says about all three. Nothing for what an older EFMR does not know.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Play {
    pub voices: Option<Voices>,
    pub login: Option<Login>,
    pub dash: Option<Dash>,
}

/// Nothing while another request has the pipe.
pub fn play_if_free(control: &Control) -> Answer<Option<Play>> {
    fn told<T: DeserializeOwned>(control: &Control, connection: &mut Connection, command: &str) -> Answer<Option<T>> {
        match ask(control, connection, &[command]) {
            Ok(answer) => Ok(Some(answer)),
            Err(error) if error.remote().is_some() => Ok(None),
            Err(error) => Err(error),
        }
    }
    control.session_if_free(|connection| {
        Ok(Play {
            voices: told(control, connection, "voices")?.map(Voices::told),
            login: told(control, connection, "login")?.map(Login::told),
            dash: told(control, connection, "dash")?,
        })
    })
}

/// Between two questions of a comparison.
pub(crate) const STEP: Duration = Duration::from_millis(100);

/// Measures the scene with the Mods and without them and answers when that has ended, also when something stopped it.
/// The game has to be in front, which EFMR notices a moment later.
pub(crate) fn compare(control: &Control, step: Duration) -> Result<Performance> {
    const PATIENCE: Duration = Duration::from_secs(3);
    /// Both halves take seven seconds.
    const LONGEST: Duration = Duration::from_secs(25);
    let since = Instant::now();
    while let Err(error) = measure(control, PerfCommand::Compare) {
        if error.remote() != Some("unavailable") {
            return Err(error.into());
        }
        ensure!(since.elapsed() < PATIENCE, t!("desktop.efmr.perf.behind"));
        std::thread::sleep(step);
    }
    loop {
        std::thread::sleep(step * 4);
        let performance = performance(control)?;
        if performance.compare.state != CompareState::Running {
            return Ok(performance);
        }
        ensure!(since.elapsed() < LONGEST, control.spec.error(Failure::Timeout));
    }
}

#[cfg(test)]
mod tests {
    use super::{super::efmr_control::SPEC, *};
    use crate::games::endfield::control_pipe::tests::{Answer as Reply, FakePipe};

    /// Answers each command with a reply, others as an older runtime does.
    fn serve(answers: &[(&str, Value)]) -> FakePipe {
        let answers: Vec<(String, Value)> = answers.iter().map(|(line, value)| ((*line).to_owned(), value.clone())).collect();
        FakePipe::serve(move |request| {
            let line = std::iter::once(&request.command).chain(&request.arguments).cloned().collect::<Vec<_>>().join(" ");
            let known = answers.iter().find(|(known, _)| *known == line);
            let mut answer = known.map_or_else(|| json!({ "ok": false, "error": "unknown_command" }), |known| known.1.clone());
            answer.as_object_mut().unwrap().entry("ok").or_insert(json!(true));
            Reply::Json(answer)
        })
    }

    #[test]
    fn an_older_runtime_is_told_apart_from_one_that_refuses() {
        let old = serve(&[("pack", json!({ "ok": false, "error": "not_ready" }))]);
        let control = old.control(&SPEC);
        for missing in [motion(&control).map(drop), layers(&control).map(drop), performance(&control).map(drop)] {
            assert!(is_missing(&missing.unwrap_err()));
        }
        // The pipe takes a moment to be free again.
        let answer = std::iter::repeat_with(|| motion_if_free(&control)).find(|answer| !matches!(answer, Ok(None)));
        assert!(answer.unwrap().is_err_and(|error| is_missing(&error)));
        assert!(!is_missing(&packs(&control).unwrap_err()));
        assert!(!is_missing(&SPEC.error(Failure::NotRunning)));
    }

    #[test]
    fn a_performance_is_played_from_its_list_and_answers_with_its_state() {
        let playing = json!({ "library": 2, "phase": "playing", "current": 0, "time": 12.4, "length": 184.33, "loop": false,
            "problem": null, "sets": [{ "index": 0, "id": "a", "name": "极乐净土", "dancers": 2, "camera": true, "music": true },
                { "index": 1, "id": "b", "name": "b", "dancers": 1, "camera": false, "music": false }] });
        let pipe = serve(&[
            ("motion", playing),
            ("motion play 2 0", json!({})),
            ("motion seek 12.35", json!({})),
            ("motion loop on", json!({})),
            ("motion stop", json!({})),
            ("motion play 1 0", json!({ "ok": false, "error": "stale" })),
        ]);
        let control = pipe.control(&SPEC);
        let state = play(&control, MotionCommand::Play { library: 2, set: 0 }).unwrap();
        assert_eq!((state.phase, state.current, state.sets[0].actors, state.sets[1].camera), (Phase::Playing, Some(0), 2, false));
        for command in [MotionCommand::Seek(12.3456), MotionCommand::Repeat(true), MotionCommand::Stop] {
            play(&control, command).unwrap();
        }
        let sent = "play 2 0, motion, seek 12.35, motion, loop on, motion, stop, motion";
        assert_eq!(pipe.requests().join(", ").replace("motion ", ""), sent);
        assert_eq!(play(&control, MotionCommand::Play { library: 1, set: 0 }).unwrap_err().remote(), Some("stale"));
        assert_eq!((state.neighbour(1), state.neighbour(-1)), (Some(1), Some(1)));
        let idle = Motion { current: None, ..state };
        assert_eq!((idle.neighbour(1), idle.neighbour(-1), Motion::default().neighbour(1)), (Some(0), Some(1), None));
        let older = serve(&[("motion reload", json!({ "ok": false, "error": "malformed" }))]);
        assert!(reload_motion(&older.control(&SPEC)).is_err_and(|error| is_unread(&error) && !is_missing(&error)));
        let failed = serve(&[("motion", json!({ "phase": "idle", "problem": "no character in the world" }))]);
        assert_eq!(motion(&failed.control(&SPEC)).unwrap().problem.as_deref(), Some("场景里没有可以跳的角色"));
    }

    #[test]
    fn dancers_are_put_elsewhere_within_their_reach() {
        let moved = json!({ "phase": "playing", "cast": [{ "dancer": 1, "name": "chr_0003_endminf_postmodel", "standIn": false },
            { "dancer": 2, "name": "chr_0005_chen_postmodel", "standIn": true }],
            "places": [{ "dancer": 2, "x": 0.5, "y": 0, "z": -1, "turn": 90 }] });
        let pipe = serve(&[("motion", moved), ("motion place 2 -0.5 2 1.235 -180", json!({})), ("motion place 0 reset", json!({}))]);
        let control = pipe.control(&SPEC);
        let spot = Spot { x: -0.5, y: 3., z: 1.2346, turn: -180. };
        let state = play(&control, MotionCommand::Place { dancer: 2, spot }).unwrap();
        assert_eq!((state.cast[1].number, state.cast[1].stand_in), (2, true));
        assert_eq!((state.place(2), state.place(1)), (Spot { x: 0.5, y: 0., z: -1., turn: 90. }, Spot::default()));
        play(&control, MotionCommand::ResetPlace(0)).unwrap();
        let older = serve(&[("motion", json!({ "phase": "idle" }))]);
        assert!(motion(&older.control(&SPEC)).unwrap().places.is_none());
    }

    fn pack(index: u32, enabled: bool, required_by: &[u32]) -> Value {
        json!({ "index": index, "path": format!("Mods\\Role\\{index}"), "enabled": enabled, "keys": true, "native": true,
            "scripts": 1, "bindings": 4, "requiredBy": required_by })
    }

    #[test]
    fn packs_leave_the_run_together_with_those_that_need_them() {
        let listed = json!({ "generation": 5, "packs": [pack(0, true, &[1]), pack(1, true, &[2, 3]), pack(2, true, &[]), pack(3, false, &[])] });
        let pipe = serve(&[
            ("pack", listed),
            ("pack disable 5 0", json!({ "ok": false, "error": "required", "requiredBy": [{ "index": 1, "path": "Mods\\Role\\1", "needs": [0], "name": "$x" }] })),
            ("pack disable 5 0,1,2", json!({ "generation": 6, "failures": 1, "ms": 41.3 })),
            ("pack enable 6 0", json!({ "generation": 7 })),
            ("pack keys off 5 2", json!({ "generation": 6 })),
        ]);
        let control = pipe.control(&SPEC);
        let found = packs(&control).unwrap();
        assert_eq!((found.packs[0].required_by.clone(), found.packs[3].enabled), (vec![1], false));
        let (refused, _) = switch_packs(&control, 5, &[0], false).unwrap();
        assert_eq!(refused, Switched::Needed(vec![Need { index: 1, path: "Mods\\Role\\1".into() }]));
        // The one that is off already needs nothing.
        let all = found.with_dependents(&[0]);
        assert_eq!(all, [0, 1, 2]);
        assert_eq!(switch_packs(&control, 5, &all, false).unwrap().0, Switched::Done { failures: 1 });
        assert_eq!(switch_packs(&control, 6, &[0], true).unwrap().0, Switched::Done { failures: 0 });
        answer_keys(&control, 5, &[2], false).unwrap();
        assert_eq!(switch_packs(&control, 4, &[0], true).unwrap_err().remote(), Some("unknown_command"));
    }

    #[test]
    fn many_packs_take_several_requests_that_follow_the_generation() {
        let pipe = FakePipe::serve(|request| {
            let generation: u64 = request.arguments.get(1).and_then(|text| text.parse().ok()).unwrap_or_default();
            Reply::Json(json!({ "ok": true, "generation": generation + 1, "packs": [] }))
        });
        let all: Vec<u32> = (0..250).collect();
        switch_packs(&pipe.control(&SPEC), 5, &all, true).unwrap();
        let sent = pipe.requests();
        let starts: Vec<&str> = sent.iter().map(|line| &line[..line.len().min(17)]).collect();
        assert_eq!(starts, ["pack enable 5 0,1", "pack enable 6 120", "pack enable 7 240", "pack"]);
        assert!(sent.iter().all(|line| line.len() < 1000));
    }

    #[test]
    fn layers_are_named_and_changed_by_their_numbers() {
        let pipe = serve(&[
            ("layers", json!({ "state": "ready", "complete": true, "layers": [
                { "id": 3, "parent": null, "name": "HudPanel(Clone)", "order": 100, "canvas": true, "world": false, "hidden": false },
                { "id": 4, "parent": 3, "name": "MiniMap", "order": 100, "canvas": false, "world": false, "hidden": true }] })),
            ("layers hide 3,4", json!({})),
            ("layers show all", json!({})),
            ("layers show 9", json!({ "ok": false, "error": "not_found" })),
        ]);
        let control = pipe.control(&SPEC);
        let found = layers(&control).unwrap();
        assert_eq!((found.state, found.layers[0].label(), found.layers[1].parent), (LayersState::Ready, "HudPanel", Some(3)));
        change_layers(&control, &LayerChange::Hide(vec![3, 4])).unwrap();
        change_layers(&control, &LayerChange::ShowAll).unwrap();
        assert_eq!(change_layers(&control, &LayerChange::Show(vec![9])).unwrap_err().remote(), Some("not_found"));
        let waiting = serve(&[("layers", json!({ "state": "connecting", "complete": true, "layers": [] }))]);
        assert_eq!(layers(&waiting.control(&SPEC)).unwrap().state, LayersState::Connecting);
    }

    #[test]
    fn a_comparison_waits_for_the_game_and_for_its_end() {
        let mut asked = 0;
        let pipe = FakePipe::serve(move |request| {
            asked += 1;
            let state = |state: &str| json!({ "ok": true, "compare": { "state": state, "shown": { "fps": 119 } } });
            Reply::Json(match (request.arguments.first().map(String::as_str), asked) {
                (Some("compare"), 1) => json!({ "ok": false, "error": "unavailable" }),
                (Some("compare"), _) | (None, ..4) => state("running"),
                _ => state("done"),
            })
        });
        let found = compare(&pipe.control(&SPEC), Duration::from_millis(5)).unwrap();
        assert_eq!((found.compare.state, found.compare.shown.unwrap().fps), (CompareState::Done, 119.));
        assert_eq!(pipe.requests(), ["perf compare", "perf compare", "perf", "perf"]);
        let old = serve(&[]);
        assert!(compare(&old.control(&SPEC), Duration::from_millis(5)).is_err());
    }

    #[test]
    fn voices_the_login_and_dashes_are_asked_for_at_once() {
        let login = json!({ "state": "kept", "character": "chr_a", "motion": "", "current": null, "problem": "no such character",
            "characters": ["chr_a", "chr_b"], "motionsOf": "chr_a", "motions": ["A_idle"] });
        let dash = json!({ "state": "active", "enabled": true, "holding": null, "holds": 2, "seconds": 4.5, "missing": null,
            "characters": [{ "name": "chr_a", "support": "verified", "enabled": true, "present": true, "reason": null },
                { "name": "chr_b", "support": "no", "enabled": false, "present": false, "reason": "rides" }] });
        let pack = |file: &str, error: Value| json!({ "file": file, "name": "A", "version": "1", "author": "", "enabled": true,
            "entries": 3, "recognised": 2, "used": 1, "error": error, "problems": [] });
        let voices = json!({ "state": "active", "language": "chinese", "shortLines": "unavailable", "languages": [], "heard": ["chr_a"],
            "packs": [pack("a.bevoice", Value::Null), pack("b.bevoice", json!("none of the entries can be used"))], "missing": null });
        let some = serve(&[("login", login.clone())]);
        let pipe = serve(&[("voices", voices), ("login", login), ("dash", dash)]);
        let control = pipe.control(&SPEC);
        let found = std::iter::repeat_with(|| play_if_free(&control).unwrap()).find_map(|found| found).unwrap();
        assert_eq!(pipe.requests(), ["voices", "login", "dash"]);
        let (voices, login, dash) = (found.voices.unwrap(), found.login.unwrap(), found.dash.unwrap());
        assert_eq!(voices.short_lines, Standing::Unavailable);
        assert_eq!((voices.state, voices.packs[0].recognised, voices.packs[0].error.as_deref()), (Standing::Fine, 2, None));
        assert_eq!(voices.packs[1].error.as_deref(), Some("里面的语音都无法播放"));
        assert_eq!((login.state, login.motions_of.as_deref(), login.motions.len()), (Standing::Fine, Some("chr_a"), 1));
        assert_eq!(login.problem.as_deref(), Some("游戏里没有这名角色的模型"));
        assert_eq!(dash.state, Standing::Fine);
        assert_eq!(dash.characters.iter().map(|one| one.support).collect::<Vec<_>>(), [DashSupport::Verified, DashSupport::No]);
        // An EFMR that has only one of them.
        let found = std::iter::repeat_with(|| play_if_free(&some.control(&SPEC)).unwrap()).find_map(|found| found).unwrap();
        assert!(found.voices.is_none() && found.login.is_some() && found.dash.is_none());
    }

    #[test]
    fn the_layout_of_phones_is_told_with_the_keys() {
        let phone = json!({ "enabled": true, "state": "unavailable", "shown": "unknown", "changedBy": "none", "keysLost": 0, "missing": "Beyond.UI.X" });
        let heard = |reply: Value| {
            let pipe = serve(&[("hotkeys", reply)]);
            std::iter::repeat_with(|| phone_if_free(&pipe.control(&SPEC)).unwrap()).find_map(|found| found).unwrap()
        };
        let expected = PhoneLayout { state: Standing::Unavailable, missing: Some("Beyond.UI.X".into()) };
        assert_eq!(heard(json!({ "generation": 1, "phoneLayout": phone })), Some(expected));
        assert_eq!(heard(json!({ "generation": 1 })), None);
    }

    #[test]
    fn the_numbers_of_the_panel_and_a_comparison_are_read() {
        let times = json!({ "frames": 358, "average": 8.4, "median": 8.3, "p99": 12, "fps": 119, "low1": 88 });
        let pipe = serve(&[
            ("perf", json!({ "panel": true, "hidden": false, "seconds": 9.99, "frames": 1190, "average": 8.395, "median": 8.31,
                "p99": 12.02, "fps": 119.1, "low1": 83.2, "hitch": { "ms": 45.1, "ago": 12.3 },
                "memory": { "usage": 10035.2, "budget": 15257.6, "peak": 10240 }, "mods": { "ms": 1.236, "draws": 312 },
                "packs": [{ "path": "Mods\\Role\\Coat", "ms": 0.41, "draws": 42 }],
                "compare": { "state": "done", "part": null, "remaining": 0, "reason": null, "shown": times.clone(), "hidden": times } })),
            ("perf show", json!({ "panel": true })),
            ("perf compare", json!({ "ok": false, "error": "unavailable" })),
        ]);
        let control = pipe.control(&SPEC);
        let found = performance_if_free(&control).unwrap().unwrap();
        assert_eq!((found.times.frames, found.times.low1, found.hitch.unwrap().ms), (1190, 83.2, 45.1));
        assert_eq!((found.packs[0].path.as_str(), found.mods.draws, found.compare.state), ("Mods\\Role\\Coat", 312., CompareState::Done));
        assert_eq!(found.compare.hidden.unwrap().frames, 358);
        let started = measure(&control, PerfCommand::Show).unwrap();
        assert!(started.panel && started.times.frames == 0 && started.hitch.is_none());
        assert_eq!(measure(&control, PerfCommand::Compare).unwrap_err().remote(), Some("unavailable"));
    }
}
