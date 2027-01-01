//! The commands of SPF's control pipe beyond the controls of Mods. Every one answers with what the game says; the
//! numbers of Mods, keys and components are those of the reply they were taken from.

use serde::de::DeserializeOwned;

use super::{
    key::{SpfKey, key_text},
    said,
    settings::SpfProblem,
};
use crate::{
    games::endfield::control_pipe::{Control, ControlError, Failure},
    prelude::*,
    support::js,
};

pub type Answer<T> = std::result::Result<T, ControlError>;

fn call<T: DeserializeOwned>(control: &Control, words: &[&str]) -> Answer<T> {
    control.call(words[0], &words[1..])
}

fn done(control: &Control, words: &[&str]) -> Answer<()> {
    call::<IgnoredReply>(control, words).map(drop)
}

#[derive(Deserialize)]
struct IgnoredReply {}

const fn bit(on: bool) -> &'static str {
    if on { "1" } else { "0" }
}

/// Which commands the running SPF has. An older one names none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Features(Option<Vec<String>>);

impl Features {
    pub fn new(words: Option<Vec<String>>) -> Self {
        Self(words)
    }
    /// The SPF in the game is from before the settings of its features.
    pub fn is_old(&self) -> bool {
        self.0.is_none()
    }
    pub fn has(&self, word: &str) -> bool {
        self.0.as_ref().is_some_and(|words| words.iter().any(|known| known == word))
    }
}

pub fn features(control: &Control) -> Answer<Features> {
    Ok(Features::new(control.status()?.features))
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SettingsReply {
    pub errors: Vec<SpfProblem>,
}

/// Has SPF read its settings files again, without touching the Mods.
pub fn settings(control: &Control) -> Answer<SettingsReply> {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Reply {
        errors: Vec<FileError>,
    }
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct FileError {
        file: String,
        text: String,
    }
    let reply: Reply = call(control, &["settings"])?;
    let problem = |error: FileError| SpfProblem { file: error.file, line: None, text: said::setting(&error.text), field: None };
    Ok(SettingsReply { errors: reply.errors.into_iter().map(problem).collect() })
}

/// Stops what a Mod's manifest does in this run, or lets it go on.
pub fn pause(control: &Control, generation: u32, program: u32, paused: bool) -> Answer<()> {
    done(control, &["pause", &generation.to_string(), &program.to_string(), bit(paused)])
}

/// Gives a Mod, or all of them, the author's own values again and saves that.
pub fn reset(control: &Control, generation: u32, program: Option<u32>) -> Answer<()> {
    let program = program.map_or_else(|| "all".to_owned(), |program| program.to_string());
    done(control, &["reset", &generation.to_string(), &program])
}

/// Whether the keys of a Mod answer, which is saved.
pub fn answer_keys(control: &Control, generation: u32, program: u32, on: bool) -> Answer<()> {
    done(control, &["keys", &generation.to_string(), &program.to_string(), bit(on)])
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    #[default]
    Error,
    Warning,
}

/// Something wrong with a Mod's manifest. Without a Mod it is about a settings file of SPF's or a work that cannot be
/// played, and `said` has the words for it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct LoadError {
    #[serde(rename = "mod")]
    pub mod_id: String,
    pub file: String,
    pub line: u32,
    pub severity: Severity,
    pub text: String,
    /// The line itself.
    pub source: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct LoadErrors {
    /// Those that keep a Mod from loading come first.
    pub errors: Vec<LoadError>,
    pub truncated: bool,
}

pub fn errors(control: &Control) -> Answer<LoadErrors> {
    call(control, &["errors"])
}

/// A key of a Mod in the game.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LiveKey {
    pub index: u32,
    #[serde(rename = "mod")]
    pub mod_id: String,
    /// The number of the Mod, for what concerns all of it.
    pub mod_index: u32,
    /// The folder of its manifest.
    pub root: String,
    pub binding: String,
    pub label: String,
    pub key: String,
    pub default: String,
    /// It steps backwards.
    pub reverse: bool,
    /// Who else has the key, in SPF's words.
    pub conflicts: Vec<String>,
    pub enabled: bool,
}

/// A key of SPF's own.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LiveFrameworkKey {
    /// `panel`, or `view.toggle` for an entry of a feature.
    pub id: String,
    pub label: String,
    pub key: String,
    /// It answers now. The keys of the camera wait for its flight.
    pub active: bool,
    /// Something else has the key, so this one does nothing.
    pub taken: bool,
    /// Who else has it, in SPF's words.
    pub conflicts: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LiveKeys {
    pub generation: u32,
    pub keys: Vec<LiveKey>,
    pub framework: Vec<LiveFrameworkKey>,
    pub menu_only: bool,
}

pub fn hotkeys(control: &Control) -> Answer<LiveKeys> {
    call(control, &["hotkeys"])
}

/// What becomes of a key.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum KeyChange {
    Set(SpfKey),
    Clear,
    /// The author's own.
    Default,
}

impl KeyChange {
    pub(super) fn text(&self) -> String {
        match self {
            Self::Set(key) => key.to_string(),
            Self::Clear => key_text(None),
            Self::Default => "default".into(),
        }
    }
}

/// `index` is of the `hotkeys` of this generation.
pub fn bind(control: &Control, generation: u32, index: u32, change: &KeyChange) -> Answer<()> {
    done(control, &["bind", &generation.to_string(), &index.to_string(), &change.text()])
}

/// A Mod in the current scene.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ActiveMod {
    pub index: u32,
    pub id: String,
    pub root: String,
    /// It is on the character the player moves.
    pub player: bool,
    pub on_screen: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ActiveCharacter {
    /// The character's name in resource paths, `Alf`.
    pub code: String,
    pub name: String,
    /// The body.
    pub mesh: String,
    /// Every mesh on the character, by which a Mod without a manifest can be found.
    pub meshes: Vec<String>,
    pub player: bool,
    pub on_screen: bool,
    /// `player`, `team`, or what a manifest calls the others.
    pub role: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Player {
    pub code: String,
    pub mesh: String,
}

/// Who is in the scene and which Mods are on them.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Active {
    pub mods: Vec<ActiveMod>,
    pub characters: Vec<ActiveCharacter>,
    pub player: Option<Player>,
}

pub fn active(control: &Control) -> Answer<Active> {
    call(control, &["active"])
}

/// Nothing while another request has the pipe.
pub fn active_if_free(control: &Control) -> Answer<Option<Active>> {
    control.call_if_free("active", &[])
}

/// A part of SPF's work and its milliseconds in a frame.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Cost {
    #[serde(alias = "id")]
    pub name: String,
    pub ms: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Perf {
    /// 0 in the first answer, which starts the measurement. SPF counts on for five seconds after each.
    pub fps: f64,
    /// Frames on the screen with those that DLSS makes. Nothing without them.
    pub shown: Option<f64>,
    /// The engine does not tell its count, so the numbers may be too low.
    pub estimated: bool,
    /// Of the slowest hundredth of the frames.
    pub low1: f64,
    pub frame_ms: f64,
    /// SPF's own part of it.
    pub spf_ms: f64,
    /// Milliseconds of the last frames, at most 240.
    pub history: Vec<f64>,
    pub mods: Vec<Cost>,
    pub features: Vec<Cost>,
}

pub fn perf(control: &Control) -> Answer<Perf> {
    call(control, &["perf"])
}

/// Writes a snapshot and answers with its place.
pub fn diagnostics(control: &Control) -> Answer<PathBuf> {
    #[derive(Deserialize)]
    struct Reply {
        file: String,
    }
    let reply: Reply = call(control, &["diagnostics"])?;
    let file = Path::new(&reply.file);
    // It stays inside of the data folder.
    let is_plain = file.components().all(|part| matches!(part, std::path::Component::Normal(_)));
    if is_plain && !reply.file.is_empty() { Ok(control.root.join(file)) } else { Err(control.spec.error(Failure::Protocol)) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CameraMode {
    #[default]
    Off,
    Free,
    Held,
}

/// Why the camera cannot be turned on now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CameraBlock {
    #[default]
    None,
    Loading,
    Cutscene,
    Dialogue,
    Photo,
    Disabled,
    Unsupported,
    #[serde(other)]
    Other,
}

impl CameraBlock {
    /// The name of its text below `desktop.spf.view.blocked`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Loading => "loading",
            Self::Cutscene => "cutscene",
            Self::Dialogue => "dialogue",
            Self::Photo => "photo",
            Self::Disabled => "disabled",
            Self::Unsupported => "unsupported",
            Self::Other => "other",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CameraState {
    pub on: bool,
    pub mode: CameraMode,
    pub available: bool,
    pub blocked: CameraBlock,
    /// How SPF moves the game's camera: `modifier`, `viewpoint`, `actor` or `none`.
    pub source: String,
    pub keyframes: u32,
    pub playing: bool,
    /// Vertical degrees.
    pub fov: f64,
    /// Metres, in Unreal's axes.
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct HudState {
    pub hidden: bool,
    pub available: bool,
}

/// What the game is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Scene {
    pub loading: bool,
    pub cutscene: bool,
    pub dialogue: bool,
    pub photo: bool,
    pub menu: bool,
    pub fight: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ViewState {
    pub camera: CameraState,
    pub hud: HudState,
    pub freeze: bool,
    pub scene: Scene,
}

/// A use of the view that answers with how it is then.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ViewCommand {
    State,
    CameraOn,
    CameraOff,
    Hold,
    Release,
    ResetCamera,
    AddKeyframe,
    PlayKeyframes,
    StopKeyframes,
    ClearKeyframes,
    /// Into the file of this number, `camera\<number>.json`.
    SaveKeyframes(u32),
    LoadKeyframes(u32),
    HideHud(bool),
    Freeze(bool),
}

pub fn view(control: &Control, command: &ViewCommand) -> Answer<ViewState> {
    let place = match command {
        ViewCommand::SaveKeyframes(place) | ViewCommand::LoadKeyframes(place) => place.to_string(),
        _ => String::new(),
    };
    let words: &[&str] = match command {
        ViewCommand::State => &["state"],
        ViewCommand::CameraOn => &["camera", "on"],
        ViewCommand::CameraOff => &["camera", "off"],
        ViewCommand::Hold => &["camera", "hold"],
        ViewCommand::Release => &["camera", "release"],
        ViewCommand::ResetCamera => &["camera", "reset"],
        ViewCommand::AddKeyframe => &["key", "add"],
        ViewCommand::PlayKeyframes => &["key", "play"],
        ViewCommand::StopKeyframes => &["key", "stop"],
        ViewCommand::ClearKeyframes => &["key", "clear"],
        ViewCommand::SaveKeyframes(_) => &["key", "save", &place],
        ViewCommand::LoadKeyframes(_) => &["key", "load", &place],
        ViewCommand::HideHud(on) => &["hud", bit(*on)],
        ViewCommand::Freeze(on) => &["freeze", bit(*on)],
    };
    control.call("view", words)
}

/// A folder with movements, music and a camera.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MotionSet {
    pub index: u32,
    /// The name of its folder.
    pub id: String,
    pub name: String,
    /// How many characters it moves.
    pub actors: u32,
    pub camera: bool,
    pub music: bool,
    pub seconds: Option<f64>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MotionSets {
    pub folder: PathBuf,
    /// Their lengths are still being read.
    pub scanning: bool,
    pub sets: Vec<MotionSet>,
}

pub fn motion_sets(control: &Control) -> Answer<MotionSets> {
    let mut list: MotionSets = call(control, &["motion", "list"])?;
    for set in &mut list.sets {
        set.error = set.error.take().map(|error| said::movement(&error));
    }
    Ok(list)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Playing {
    #[default]
    Idle,
    Playing,
    Paused,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MotionState {
    pub state: Playing,
    /// It is still being read.
    pub loading: bool,
    pub set: Option<u32>,
    pub name: Option<String>,
    pub time: f64,
    pub length: f64,
    pub speed: f64,
    pub volume: f64,
    pub actors: u32,
    /// Why it stopped, a word or a sentence of SPF's. `ending` has it for the player.
    pub reason: Option<String>,
    /// What does not work while it plays, such as a sound that cannot be read.
    pub problem: Option<String>,
}

impl MotionState {
    /// Why it stopped or did not begin, when that was not the player's wish.
    pub fn ending(&self) -> Option<String> {
        self.reason.as_deref().and_then(said::ending)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MotionCommand {
    State,
    /// `actors` limits how many characters take part.
    #[serde(rename_all = "camelCase")]
    Play { set: u32, actors: Option<u32> },
    Pause,
    Resume,
    Stop,
    Next,
    Previous,
    Seek(f64),
    Speed(f64),
    Volume(f64),
}

/// Answers with the state after the command. Nothing where SPF only says that it was done.
pub fn motion(control: &Control, command: &MotionCommand) -> Answer<MotionState> {
    let number = |value: f64| js::number((value * 1000.).round() / 1000.);
    let words: Vec<String> = match command {
        MotionCommand::State => vec!["state".into()],
        MotionCommand::Play { set, actors } => {
            ["play".into(), set.to_string()].into_iter().chain(actors.map(|count| count.to_string())).collect()
        }
        MotionCommand::Pause => vec!["pause".into()],
        MotionCommand::Resume => vec!["resume".into()],
        MotionCommand::Stop => vec!["stop".into()],
        MotionCommand::Next => vec!["next".into()],
        MotionCommand::Previous => vec!["previous".into()],
        MotionCommand::Seek(seconds) => vec!["seek".into(), number(*seconds)],
        MotionCommand::Speed(speed) => vec!["speed".into(), number(*speed)],
        MotionCommand::Volume(volume) => vec!["volume".into(), number(*volume)],
    };
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let mut state: MotionState = control.session(|connection| {
        let reply = connection.request("motion", &words)?.accepted(control.spec)?;
        // A reply without the state is followed by a question for it.
        if reply.has("state") { reply.read(control.spec) } else { connection.request("motion", &["state"])?.read(control.spec) }
    })?;
    state.problem = state.problem.take().map(|problem| said::movement(&problem));
    Ok(state)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MediaTextures {
    pub count: u32,
    /// Still being read.
    pub waiting: u32,
    pub failed: u32,
    pub mib: f64,
}

/// What Mods have in use of their own files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MediaState {
    pub sounds: u32,
    pub textures: MediaTextures,
    pub meshes: u32,
}

/// `stop` ends sounds and sequences first.
pub fn media(control: &Control, stop: bool) -> Answer<MediaState> {
    call(control, &["media", if stop { "stop" } else { "state" }])
}

/// A component of a character in the scene.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Component {
    pub id: u32,
    pub role: String,
    pub actor: String,
    pub mesh: String,
    pub skeleton: String,
    pub visible: bool,
    pub lod: i32,
    pub lods: u32,
    pub slots: u32,
    /// The Mods on it.
    pub mods: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Components {
    pub total: u32,
    /// The game is still being searched, and only the player's are certain to be here. Ask again.
    pub scanning: bool,
    pub components: Vec<Component>,
}

/// A page of a list and where the next one starts.
fn pages<T>(control: &Control, what: &str, mut take: impl FnMut(Value) -> Option<T>) -> Answer<Vec<T>> {
    /// A scene has hundreds of them; more would only be a loop.
    const MOST: usize = 40;
    control.session(|connection| {
        let mut pages = Vec::new();
        let mut offset = None::<u64>;
        while pages.len() < MOST {
            let start = offset.map(|offset| offset.to_string());
            let words: Vec<&str> = std::iter::once(what).chain(start.as_deref()).collect();
            let page: Value = connection.request("inspect", &words)?.read(control.spec)?;
            let next = page.get("next").and_then(Value::as_u64).filter(|next| offset.is_none_or(|offset| *next > offset));
            pages.push(take(page).ok_or_else(|| control.spec.error(Failure::Protocol))?);
            offset = next;
            if offset.is_none() {
                break;
            }
        }
        Ok(pages)
    })
}

pub fn components(control: &Control) -> Answer<Components> {
    let found: Vec<Components> = pages(control, "components", |page| serde_json::from_value(page).ok())?;
    let total = found.first().map(|page| page.total).unwrap_or_default();
    let scanning = found.iter().any(|page| page.scanning);
    Ok(Components { total, scanning, components: found.into_iter().flat_map(|page| page.components).collect() })
}

/// A part of the game's interface with what is in it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Widget {
    pub class: String,
    pub name: String,
    pub visible: bool,
    /// The panel of the game's main widget it is in.
    pub layer: String,
    pub children: Vec<WidgetPart>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct WidgetPart {
    pub name: String,
    pub class: String,
    pub visible: bool,
    pub depth: u32,
    /// The class of the nested widget it belongs to.
    #[serde(rename = "in")]
    pub inside: Option<String>,
}

pub fn widgets(control: &Control) -> Answer<Vec<Widget>> {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Page {
        widgets: Vec<Widget>,
    }
    let found: Vec<Page> = pages(control, "widgets", |page| serde_json::from_value(page).ok())?;
    Ok(found.into_iter().flat_map(|page| page.widgets).collect())
}

/// A material slot of a component.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Slot {
    pub index: u32,
    pub name: String,
    pub material: String,
    pub parent: String,
    /// `Opaque`, `Masked`, `Translucent`.
    pub blend: String,
    pub shown: bool,
    pub scalars: Vec<(String, f64)>,
    pub vectors: Vec<(String, f64, f64, f64, f64)>,
    pub textures: Vec<(String, String)>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Slots {
    pub slots: Vec<Slot>,
    pub morphs: Vec<String>,
    pub bones: u32,
    /// The later slots came without their parameters.
    pub truncated: bool,
}

pub fn slots(control: &Control, component: u32) -> Answer<Slots> {
    call(control, &["inspect", "slots", &component.to_string()])
}

/// Has a component, or one slot of it, blink in the game. SPF ends one that is not renewed within 10 seconds.
pub fn mark(control: &Control, component: u32, slot: Option<u32>, on: bool) -> Answer<()> {
    let slot = slot.map_or_else(|| "-1".to_owned(), |slot| slot.to_string());
    done(control, &["inspect", "mark", &component.to_string(), &slot, bit(on)])
}

/// A `mod.ini` to start from.
pub fn sample(control: &Control, component: u32) -> Answer<String> {
    #[derive(Deserialize)]
    struct Reply {
        text: String,
    }
    call::<Reply>(control, &["inspect", "sample", &component.to_string()]).map(|reply| reply.text)
}

#[cfg(test)]
mod tests {
    use super::{super::control::SPEC, *};
    use crate::games::endfield::control_pipe::tests::{Answer as Reply, FakePipe};

    /// Answers each command with a reply, others as unknown.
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
    fn an_older_spf_names_no_commands_and_refuses_new_ones() {
        let old = serve(&[("status", json!({ "version": "1.0.6.2", "ready": true }))]);
        let control = old.control(&SPEC);
        assert!(features(&control).unwrap().is_old());
        assert_eq!(view(&control, &ViewCommand::State).unwrap_err().remote(), Some("unknown_command"));
        let new = serve(&[("status", json!({ "ready": true, "features": ["settings", "view"] }))]);
        let known = features(&new.control(&SPEC)).unwrap();
        assert_eq!((known.is_old(), known.has("view"), known.has("motion")), (false, true, false));
    }

    #[test]
    fn mods_are_paused_reset_and_bound_by_the_numbers_of_their_list() {
        let pipe = serve(&[
            ("pause 4 2 1", json!({})),
            ("reset 4 2", json!({})),
            ("reset 4 all", json!({})),
            ("keys 4 2 0", json!({})),
            ("bind 4 7 Ctrl+Num1", json!({})),
            ("bind 4 7 none", json!({})),
            ("bind 4 7 default", json!({})),
            ("errors", json!({ "truncated": true, "errors": [
                { "mod": "Coat", "file": "D:\\Mods\\Coat\\mod.ini", "line": 12, "severity": "warning", "text": "Unknown" },
                { "mod": "Hat", "text": "Broken" }] })),
            ("hotkeys", json!({ "generation": 4, "menuOnly": true,
                "keys": [{ "index": 7, "mod": "Coat", "root": "D:\\Mods\\Coat", "binding": "group:sleeves", "label": "袖子",
                    "key": "Num 1", "default": "Num 1", "back": "Shift+Num 1", "modIndex": 2, "conflicts": ["Hat/帽子"], "enabled": true }],
                "framework": [{ "id": "panel", "label": "面板", "key": "Ins", "active": true, "taken": false, "conflicts": [] },
                    { "id": "view.toggle", "key": "F7", "active": true, "taken": true, "conflicts": ["阿芙: 袖子"] },
                    { "id": "view.forward", "key": "W", "active": false, "taken": false, "conflicts": [] }] })),
        ]);
        let control = pipe.control(&SPEC);
        pause(&control, 4, 2, true).unwrap();
        reset(&control, 4, Some(2)).unwrap();
        reset(&control, 4, None).unwrap();
        answer_keys(&control, 4, 2, false).unwrap();
        for change in [KeyChange::Set(SpfKey::parse("ctrl+num 1").unwrap()), KeyChange::Clear, KeyChange::Default] {
            bind(&control, 4, 7, &change).unwrap();
        }
        let errors = errors(&control).unwrap();
        assert!(errors.truncated && errors.errors[0].severity == Severity::Warning && errors.errors[0].line == 12);
        assert_eq!((errors.errors[1].severity, errors.errors[1].line), (Severity::Error, 0));
        let keys = hotkeys(&control).unwrap();
        assert_eq!((keys.generation, keys.menu_only, keys.keys[0].mod_index), (4, true, 2));
        assert_eq!(keys.framework.iter().map(|key| key.taken).collect::<Vec<_>>(), [false, true, false]);
    }

    #[test]
    fn the_scene_the_work_and_a_snapshot_are_read() {
        let pipe = serve(&[
            ("active", json!({ "mods": [{ "index": 1, "id": "Coat", "root": "D:\\Coat", "player": true, "onScreen": true }],
                "characters": [{ "code": "Alf", "name": "阿芙", "mesh": "/Game/A", "player": true, "onScreen": true, "role": "player" }],
                "player": { "code": "Alf", "mesh": "/Game/A" } })),
            ("perf", json!({ "fps": 118.5, "low1": 80, "frameMs": 8.4, "spfMs": 0.2, "history": [8.1, 8.6],
                "mods": [{ "id": "Coat", "ms": 0.1 }], "features": [{ "name": "view", "ms": 0.05 }] })),
            ("diagnostics", json!({ "file": "diagnostics_dump.txt" })),
            ("media stop", json!({ "sounds": 1, "volume": 0.8, "textures": { "count": 3, "waiting": 0, "failed": 1, "mib": 64 },
                "meshes": 1, "sequence": null })),
        ]);
        let control = pipe.control(&SPEC);
        let scene = active(&control).unwrap();
        assert_eq!((scene.player.unwrap().code.as_str(), scene.mods[0].on_screen), ("Alf", true));
        let perf = perf(&control).unwrap();
        assert_eq!((perf.history.len(), perf.mods[0].name.as_str(), perf.features[0].name.as_str()), (2, "Coat", "view"));
        let media = media(&control, true).unwrap();
        assert_eq!((media.sounds, media.textures.failed, media.textures.mib), (1, 1, 64.));
        assert_eq!(diagnostics(&control).unwrap(), control.root.join("diagnostics_dump.txt"));
        let outside = serve(&[("diagnostics", json!({ "file": "..\\..\\x.txt" }))]);
        assert_eq!(diagnostics(&outside.control(&SPEC)).unwrap_err().failure, Failure::Protocol);
    }

    #[test]
    fn the_view_answers_with_how_it_is_then() {
        let state = json!({ "camera": { "on": true, "mode": "free", "available": true, "blocked": "none", "source": "modifier",
            "keyframes": 3, "fov": 60.0, "x": 1 }, "hud": { "hidden": true, "available": true }, "freeze": false,
            "scene": { "fight": true } });
        let blocked = json!({ "camera": { "blocked": "swimming", "available": false } });
        let pipe = serve(&[
            ("view state", blocked),
            ("view camera on", state.clone()),
            ("view key save 2", state.clone()),
            ("view hud 1", state.clone()),
            ("view freeze 0", state),
        ]);
        let control = pipe.control(&SPEC);
        assert_eq!(view(&control, &ViewCommand::State).unwrap().camera.blocked, CameraBlock::Other);
        for command in [ViewCommand::SaveKeyframes(2), ViewCommand::HideHud(true), ViewCommand::Freeze(false)] {
            view(&control, &command).unwrap();
        }
        let flying = view(&control, &ViewCommand::CameraOn).unwrap();
        assert_eq!((flying.camera.mode, flying.camera.keyframes, flying.hud.hidden), (CameraMode::Free, 3, true));
        assert!(flying.scene.fight && flying.camera.blocked == CameraBlock::None);
    }

    #[test]
    fn a_movement_answers_with_its_state_also_after_a_plain_reply() {
        let state = json!({ "state": "playing", "set": 1, "name": "极乐净土", "time": 1.2, "length": 200, "speed": 1, "volume": 0.8,
            "actors": 1, "reason": null });
        let pipe = serve(&[
            ("motion list", json!({ "folder": "D:\\MMD", "sets": [
                { "index": 1, "name": "极乐净土", "actors": 1, "camera": true, "music": true, "seconds": 200.5, "error": null },
                { "index": 2, "name": "b", "error": "face names a missing file" }] })),
            ("motion state", state.clone()),
            ("motion play 1 2", json!({})),
            ("motion seek 12.346", state),
            ("motion volume 0.5", json!({})),
            ("motion stop", json!({ "state": "idle", "set": null, "name": null, "reason": "stopped", "problem": null })),
            ("motion next", json!({ "state": "idle", "reason": "b.vmd: not a VMD motion file", "problem": "music: the file broke off" })),
        ]);
        let control = pipe.control(&SPEC);
        let sets = motion_sets(&control).unwrap();
        assert_eq!((sets.sets[0].seconds, sets.sets[0].error.clone()), (Some(200.5), None));
        assert_eq!(sets.sets[1].error.as_deref(), Some("set.ini 里 face 指定的文件不存在"));
        let next = motion(&control, &MotionCommand::Next).unwrap();
        assert_eq!(next.ending().as_deref(), Some("b.vmd：不是 VMD 动作文件"));
        assert_eq!(next.problem.as_deref(), Some("音乐：文件不完整"));
        let playing = motion(&control, &MotionCommand::Play { set: 1, actors: Some(2) }).unwrap();
        assert_eq!((playing.state, playing.set), (Playing::Playing, Some(1)));
        assert!(motion(&control, &MotionCommand::Stop).is_ok_and(|state| state.name.is_none()));
        motion(&control, &MotionCommand::Seek(12.3456)).unwrap();
        motion(&control, &MotionCommand::Volume(0.5)).unwrap();
        let sent = "list, next, play 1 2, state, stop, seek 12.346, volume 0.5, state";
        assert_eq!(pipe.requests().join(", ").replace("motion ", ""), sent);
        assert!(motion(&control, &MotionCommand::Previous).is_err());
    }

    #[test]
    fn the_inspector_reads_every_page_and_marks_one_part() {
        let component = |id: u32| json!({ "id": id, "role": "player", "mesh": "/Game/A", "visible": true, "lod": 0, "lods": 4, "slots": 12, "mods": ["Coat"] });
        let pipe = serve(&[
            ("inspect components", json!({ "total": 3, "next": 2, "scanning": true, "components": [component(7), component(8)] })),
            ("inspect components 2", json!({ "total": 3, "next": null, "components": [component(9)] })),
            ("inspect widgets", json!({ "total": 1, "next": null, "widgets": [{ "name": "HUD", "class": "WBP_Hud_C", "visible": true,
                "layer": "LayerDefault", "children": [{ "name": "Canvas", "class": "CanvasPanel", "visible": true, "depth": 0 }] }] })),
            ("inspect slots 7", json!({ "slots": [{ "index": 0, "name": "M_Body", "material": "/Game/M", "parent": "/Game/P", "shown": true,
                "scalars": [["Roughness", 0.5]], "vectors": [["Tint", 1, 1, 1, 1]], "textures": [["BaseColor", "/Game/T"]] }],
                "morphs": ["Smile"], "bones": 433 })),
            ("inspect mark 7 -1 1", json!({})),
            ("inspect mark 7 3 0", json!({})),
            ("inspect sample 7", json!({ "text": "[Mod]\nid=x\n" })),
        ]);
        let control = pipe.control(&SPEC);
        let found = components(&control).unwrap();
        assert_eq!((found.total, found.components.iter().map(|one| one.id).collect::<Vec<_>>()), (3, vec![7, 8, 9]));
        assert!(found.scanning);
        let hud = widgets(&control).unwrap().remove(0);
        assert_eq!((hud.class.as_str(), hud.children[0].name.as_str(), &hud.children[0].inside), ("WBP_Hud_C", "Canvas", &None));
        let slots = slots(&control, 7).unwrap();
        assert_eq!((slots.slots[0].scalars[0].1, slots.slots[0].textures[0].0.as_str(), slots.bones), (0.5, "BaseColor", 433));
        mark(&control, 7, None, true).unwrap();
        mark(&control, 7, Some(3), false).unwrap();
        assert!(sample(&control, 7).unwrap().starts_with("[Mod]"));
    }
}
