//! What the running game says about its weather, voices and squad, about outfits and about the guests on the stage
//! (`native/spf/docs/world.md`, `voice.md`, `squad.md`, `stage.md`). A field that is missing, null or of another form
//! is not known, and nothing fails for it.

use serde::{Deserializer, de::DeserializeOwned};

use super::pipe::{Answer, pages};
use crate::{
    games::{endfield::control_pipe::Control, mmd::Spot},
    i18n,
    prelude::*,
    support::js,
};

fn known<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(field: D) -> std::result::Result<T, D::Error> {
    Ok(serde_json::from_value(Value::deserialize(field)?).unwrap_or_default())
}

/// The entries of a list that can be read.
fn each<'de, D: Deserializer<'de>, T: DeserializeOwned>(field: D) -> std::result::Result<Vec<T>, D::Error> {
    let entries: Vec<Value> = known(field)?;
    Ok(entries.into_iter().filter_map(|entry| serde_json::from_value(entry).ok()).collect())
}

/// Why something has no effect now, in the words for the player.
pub fn blocked(reason: &str) -> String {
    let text = format!("desktop.spf.looks.blocked.{reason}");
    t!(if i18n::exists(&text) { text } else { "desktop.spf.looks.blocked.other".into() })
}

/// A voice language of the game's, `English(US)`, for the player.
pub fn language_name(language: &str) -> String {
    const KNOWN: [&str; 4] = ["chinese", "english", "japanese", "korean"];
    let own = language.to_ascii_lowercase();
    let known = KNOWN.into_iter().find(|name| own.starts_with(name));
    known.map_or_else(|| language.to_owned(), |name| t!(format!("desktop.spf.voice.languages.{name}")))
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct WorldState {
    #[serde(deserialize_with = "known")]
    pub blocked: Option<String>,
    /// What there is now. Some places have a weather of their own, which cannot be chosen.
    #[serde(deserialize_with = "known")]
    pub time: Option<String>,
    #[serde(deserialize_with = "known")]
    pub weather: Option<String>,
    /// Why the chosen sky does not show.
    #[serde(deserialize_with = "known")]
    pub problem: Option<String>,
}

pub fn world(control: &Control) -> Answer<WorldState> {
    control.call("world", &["state"])
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct VoiceState {
    /// What is spoken now.
    #[serde(deserialize_with = "known")]
    pub language: Option<String>,
    /// Those that are installed. Empty while SPF looks for them, a second or two after the first question.
    #[serde(deserialize_with = "known")]
    pub languages: Vec<String>,
    #[serde(deserialize_with = "known")]
    pub problem: Option<String>,
}

pub fn voice(control: &Control) -> Answer<VoiceState> {
    control.call("voice", &["state"])
}

/// What of the look of the squad works in this run. Nothing before it was tried.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SquadState {
    #[serde(deserialize_with = "known")]
    pub outline: Option<bool>,
    #[serde(deserialize_with = "known")]
    pub wet: Option<bool>,
    #[serde(deserialize_with = "known")]
    pub light: Option<bool>,
    #[serde(deserialize_with = "known")]
    pub effects: Option<bool>,
    #[serde(deserialize_with = "known")]
    pub radial_blur: Option<bool>,
}

pub fn squad(control: &Control) -> Answer<SquadState> {
    control.call("squad", &["state"])
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CastOutfit {
    #[serde(deserialize_with = "known")]
    pub id: i64,
    /// The one of the game's files.
    #[serde(deserialize_with = "known")]
    pub name: String,
    #[serde(deserialize_with = "known")]
    pub label: String,
}

/// A character the game can show.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CastMember {
    #[serde(deserialize_with = "known")]
    pub pawn: i64,
    /// The name in resource paths, `Alf`.
    #[serde(deserialize_with = "known")]
    pub code: Option<String>,
    #[serde(deserialize_with = "known")]
    pub name: String,
    #[serde(deserialize_with = "known", skip_serializing)]
    pub team: bool,
    #[serde(rename = "default", deserialize_with = "known")]
    pub own: Option<i64>,
    #[serde(deserialize_with = "each")]
    pub skins: Vec<CastOutfit>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Cast {
    /// The game is still being searched. Ask again.
    #[serde(deserialize_with = "known")]
    pub scanning: bool,
    #[serde(deserialize_with = "each")]
    pub characters: Vec<CastMember>,
}

pub fn cast(control: &Control) -> Answer<Cast> {
    let found: Vec<Cast> = pages(control, ["stage", "cast"], |page| serde_json::from_value(page).ok())?;
    let scanning = found.iter().any(|page| page.scanning);
    let mut characters: Vec<CastMember> = found.into_iter().flat_map(|page| page.characters).collect();
    characters.retain(|member| member.pawn > 0);
    characters.iter_mut().for_each(|member| member.skins.retain(|skin| skin.id > 0));
    Ok(Cast { scanning, characters })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Arrival {
    /// The game is still loading the character.
    Pending,
    Ready,
    Failed,
}

/// A character that was called to the stage. Places are metres and degrees from where the player stood then.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Guest {
    pub id: u32,
    #[serde(deserialize_with = "known")]
    pub pawn: i64,
    #[serde(deserialize_with = "known")]
    pub skin: Option<i64>,
    #[serde(deserialize_with = "known")]
    pub state: Option<Arrival>,
    #[serde(deserialize_with = "known")]
    pub problem: Option<String>,
    #[serde(deserialize_with = "known")]
    pub hidden: bool,
    #[serde(deserialize_with = "known")]
    pub poses: Vec<i64>,
    #[serde(deserialize_with = "known")]
    pub emotions: Vec<i64>,
    #[serde(deserialize_with = "known")]
    pub pose: Option<i64>,
    #[serde(deserialize_with = "known")]
    pub emotion: Option<i64>,
    /// Looks at the camera.
    #[serde(deserialize_with = "known")]
    pub looks: bool,
    #[serde(deserialize_with = "known")]
    pub forward: f64,
    #[serde(deserialize_with = "known")]
    pub right: f64,
    #[serde(deserialize_with = "known")]
    pub turn: f64,
}

impl Guest {
    pub fn spot(&self) -> Spot {
        Spot { x: self.right, y: 0., z: self.forward, turn: self.turn }
    }
    pub fn put(&mut self, spot: Spot) {
        (self.right, self.forward, self.turn) = (spot.x, spot.z, spot.turn);
    }
    /// It is there, as far as one knows.
    pub fn is_there(&self) -> bool {
        !matches!(self.state, Some(Arrival::Pending | Arrival::Failed))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct StageState {
    #[serde(deserialize_with = "known")]
    pub available: Option<bool>,
    #[serde(deserialize_with = "known")]
    pub blocked: Option<String>,
    /// How many there can be at a time.
    #[serde(deserialize_with = "known")]
    pub most: Option<usize>,
    #[serde(deserialize_with = "each")]
    pub guests: Vec<Guest>,
    /// Who was just called, in the answer to that alone.
    #[serde(rename = "guest", deserialize_with = "known")]
    pub called: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StageCommand {
    State,
    Call { pawn: i64, skin: Option<i64> },
    /// Nothing for all of them.
    Dismiss(Option<u32>),
    Place { guest: u32, spot: Spot },
    Pose { guest: u32, pose: Option<i64> },
    Emotion { guest: u32, emotion: Option<i64> },
    Hide { guest: u32, hidden: bool },
    Look { guest: u32, on: bool },
}

impl StageCommand {
    fn words(&self) -> Vec<String> {
        let metres = |value: f64| js::number((value * 1000.).round() / 1000. + 0.);
        let or_none = |index: Option<i64>| index.map_or_else(|| "none".to_owned(), |index| index.to_string());
        let bit = |on: bool| u8::from(on).to_string();
        match *self {
            Self::State => vec!["state".into()],
            Self::Call { pawn, skin } => {
                ["call".into(), pawn.to_string()].into_iter().chain(skin.map(|skin| skin.to_string())).collect()
            }
            Self::Dismiss(guest) => vec!["dismiss".into(), guest.map_or_else(|| "all".into(), |guest| guest.to_string())],
            Self::Place { guest, spot } => {
                vec!["place".into(), guest.to_string(), metres(spot.z), metres(spot.x), metres(spot.turn)]
            }
            Self::Pose { guest, pose } => vec!["pose".into(), guest.to_string(), or_none(pose)],
            Self::Emotion { guest, emotion } => vec!["emotion".into(), guest.to_string(), or_none(emotion)],
            Self::Hide { guest, hidden } => vec!["hide".into(), guest.to_string(), bit(hidden)],
            Self::Look { guest, on } => vec!["look".into(), guest.to_string(), bit(on)],
        }
    }
}

/// Answers with the stage after the command.
pub fn stage(control: &Control, command: &StageCommand) -> Answer<StageState> {
    let words = command.words();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    control.call("stage", &words)
}

#[cfg(test)]
mod tests {
    use super::{super::{control::SPEC, pipe::tests::serve}, *};

    #[test]
    fn what_is_missing_or_of_another_form_is_not_known() {
        let pipe = serve(&[
            ("world state", json!({ "enabled": true, "blocked": null, "time": "dusk", "weather": 3, "problem": "no" })),
            ("voice state", json!({ "enabled": false, "languages": ["Chinese", "Japanese"], "perCharacter": false })),
            ("squad state", json!({ "enabled": true, "outline": true, "wet": false, "light": null, "radialBlur": true })),
            ("stage state", json!({})),
        ]);
        let control = pipe.control(&SPEC);
        let world = world(&control).unwrap();
        assert_eq!((world.time.as_deref(), world.weather, world.blocked), (Some("dusk"), None, None));
        let voice = voice(&control).unwrap();
        assert_eq!((voice.languages.len(), voice.language), (2, None));
        let squad = squad(&control).unwrap();
        assert_eq!((squad.outline, squad.wet, squad.light, squad.effects), (Some(true), Some(false), None, None));
        assert_eq!(stage(&control, &StageCommand::State).unwrap(), StageState::default());
        assert!(!blocked("fight").is_empty() && blocked("swimming") == blocked("other"));
        assert_eq!(["English(US)", "Japanese", "Elvish"].map(language_name), ["英语", "日语", "Elvish"]);
    }

    #[test]
    fn the_cast_is_read_to_its_end() {
        let member = |pawn: i64, code: Value| json!({ "pawn": pawn, "code": code, "name": "x", "team": true, "default": 1, "worn": null,
            "skins": [{ "id": 1, "name": "Default", "label": "" }, { "id": 0 }, "broken"] });
        let pipe = serve(&[
            ("stage cast", json!({ "scanning": false, "total": 3, "next": 2, "characters": [member(1001, json!("Alf")), member(0, json!(""))] })),
            ("stage cast 2", json!({ "scanning": true, "next": null, "characters": [
                { "pawn": 1002, "code": null, "name": "Mia", "default": 2, "skins": [{ "id": 2, "name": "Default" }, { "id": 3, "name": "Gala", "label": "晚宴" }] }] })),
        ]);
        let cast = cast(&pipe.control(&SPEC)).unwrap();
        assert!(cast.scanning);
        assert_eq!(cast.characters.iter().map(|member| (member.pawn, member.skins.len())).collect::<Vec<_>>(), [(1001, 1), (1002, 2)]);
        assert_eq!((cast.characters[1].code.as_deref(), cast.characters[1].skins[1].label.as_str()), (None, "晚宴"));
    }

    #[test]
    fn the_stage_answers_with_who_is_on_it() {
        let guests = json!([{ "id": 4, "pawn": 1001, "skin": 100101, "state": "ready", "problem": null, "hidden": false, "looks": true,
            "poses": [0, 1, 2], "emotions": [0], "pose": 1, "emotion": null, "forward": 1.5, "right": -0.5, "turn": 180 },
            { "id": 5, "pawn": 1002, "state": "lost", "poses": null }]);
        let state = json!({ "enabled": true, "available": true, "blocked": null, "route": "photo", "most": 4, "guests": guests });
        let mut called = state.clone();
        called["guest"] = json!(4);
        let commands = [
            (StageCommand::Call { pawn: 1002, skin: None }, "stage call 1002"),
            (StageCommand::Place { guest: 4, spot: Spot { x: -0.0001, y: 0., z: 1.5, turn: -90. } }, "stage place 4 1.5 0 -90"),
            (StageCommand::Pose { guest: 4, pose: None }, "stage pose 4 none"),
            (StageCommand::Emotion { guest: 4, emotion: Some(0) }, "stage emotion 4 0"),
            (StageCommand::Hide { guest: 4, hidden: true }, "stage hide 4 1"),
            (StageCommand::Dismiss(Some(5)), "stage dismiss 5"),
            (StageCommand::Dismiss(None), "stage dismiss all"),
        ];
        let others = commands.iter().map(|(_, line)| (*line, state.clone()));
        let answers: Vec<(&str, Value)> = others.chain([("stage call 1001 100102", called)]).collect();
        let pipe = serve(&answers);
        let control = pipe.control(&SPEC);
        let now = stage(&control, &StageCommand::Call { pawn: 1001, skin: Some(100_102) }).unwrap();
        assert_eq!((now.called, now.guests.len(), now.most), (Some(4), 2, Some(4)));
        let guest = &now.guests[0];
        assert_eq!((guest.state, guest.pose, guest.emotion, guest.looks), (Some(Arrival::Ready), Some(1), None, true));
        assert_eq!(guest.spot(), Spot { x: -0.5, y: 0., z: 1.5, turn: 180. });
        assert_eq!((now.guests[1].state, now.guests[1].poses.len()), (None, 0));
        for (command, line) in commands {
            assert_eq!(stage(&control, &command).unwrap().called, None, "{line}");
        }
        assert!(stage(&control, &StageCommand::Look { guest: 4, on: true }).is_err());
    }
}
