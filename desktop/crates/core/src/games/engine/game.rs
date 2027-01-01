//! What the running Wuthering Waves says about its own look: how far the engine got with the game's objects, what came of
//! each setting of `mira-game.ini`, and the controls of its interface. `objects.md` and `game.md` of
//! `native/xxmi-runtime/qaqr/docs` describe the answers.

use std::collections::BTreeMap;

use super::{
    control::SPEC,
    pipe::Answer,
    settings::{EngineField, EngineFile},
};
use crate::{
    games::endfield::control_pipe::{Connection, Control, Failure},
    i18n,
    prelude::*,
};

/// The feature of a build with this, and its command.
pub const FEATURE: &str = "game";

/// How far the engine got. Each step begins once the one before proved right.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LayerState {
    #[default]
    Off,
    /// The run before ended too early with it. It stays off until the settings are saved again.
    Stopped,
    Waiting,
    Searching,
    Entering,
    Proving,
    Ready,
    /// It can look and change nothing.
    Limited,
    Failed,
    /// It gives everything back. So does whatever a newer build calls it.
    #[serde(other)]
    Closing,
}

impl LayerState {
    /// It is on its way to being ready.
    pub fn is_busy(self) -> bool {
        matches!(self, Self::Waiting | Self::Searching | Self::Entering | Self::Proving)
    }
}

/// A part of the game's look.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct LayerPart {
    pub name: String,
    /// It ran into faults and is off until the game starts again.
    pub failed: bool,
    /// Why its section of the file is not in use.
    pub problem: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Layer {
    pub state: LayerState,
    /// What it stopped at.
    pub missing: Option<String>,
    /// Why, in English.
    pub why: Option<String>,
    pub features: Vec<LayerPart>,
}

/// What came of a setting in the running game.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Nothing is set.
    #[default]
    Game,
    Held,
    /// There is nothing now that it could be done to.
    Waiting,
    /// The game keeps writing its own value.
    Contested,
    /// This game has nothing of the kind.
    Unsupported,
    /// The voices of the language are not installed.
    MissingPack,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Item {
    id: String,
    state: Outcome,
    /// Whether something that is not set would do anything. Nothing while that is not known.
    usable: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
struct Language {
    id: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Part {
    items: Vec<Item>,
    /// Only of the voices: what is spoken, and what is installed once that was found out.
    current: Option<String>,
    installed: Vec<Language>,
    listed: bool,
}

/// The game's look in the running game.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GameLook {
    pub layer: Layer,
    /// What came of the settings, as far as the game could be asked.
    pub outcomes: BTreeMap<EngineField, Outcome>,
    /// The languages whose voices are installed. Nothing while that is not known.
    pub languages: Option<Vec<String>>,
    /// The one that is spoken now.
    pub language: Option<String>,
}

impl GameLook {
    /// A setting that does nothing in this version of the game.
    pub fn lacks(&self, field: EngineField) -> bool {
        self.outcomes.get(&field) == Some(&Outcome::Unsupported)
    }

    pub fn part(&self, name: &str) -> Option<&LayerPart> {
        self.layer.features.iter().find(|part| part.name == name)
    }
}

/// The settings of a part, by their names in the file.
fn fields(part: &str) -> impl Iterator<Item = (&'static str, EngineField)> {
    EngineField::ALL.iter().filter(move |field| field.section(EngineFile::Game) == Some(part)).map(|field| (field.key(), *field))
}

/// Nothing while something else has the pipe.
pub fn look(control: &Control) -> Answer<Option<GameLook>> {
    control.session_if_free(|connection| {
        let layer: Layer = connection.request(FEATURE, &["status"])?.read(&SPEC)?;
        let mut look = GameLook { layer, ..Default::default() };
        if look.layer.state != LayerState::Ready {
            return Ok(look);
        }
        let parts: Vec<String> = look.layer.features.iter().filter(|part| !part.failed).map(|part| part.name.clone()).collect();
        for name in parts {
            if fields(&name).next().is_none() {
                continue;
            }
            // A part that cannot tell now is asked again with everything else.
            let Some(part) = accepted::<Part>(connection, &[&name])? else { continue };
            for item in part.items {
                let Some((_, field)) = fields(&name).find(|(key, _)| *key == item.id) else { continue };
                let outcome = if item.usable == Some(false) { Outcome::Unsupported } else { item.state };
                look.outcomes.insert(field, outcome);
            }
            look.language = look.language.take().or(part.current.filter(|language| !language.is_empty()));
            if part.listed {
                look.languages = Some(part.installed.into_iter().filter_map(|language| language.id).collect());
            }
        }
        Ok(look)
    })
}

/// A refusal is no answer, a broken pipe is an error.
fn accepted<T: serde::de::DeserializeOwned>(connection: &mut Connection, words: &[&str]) -> Answer<Option<T>> {
    match connection.request(FEATURE, words)?.read(&SPEC) {
        Err(error) if error.remote().is_some() => Ok(None),
        answer => answer.map(Some),
    }
}

/// A control of the game's interface.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Widget {
    /// The same in every run.
    pub id: String,
    /// What the game calls it, and its class.
    pub name: String,
    pub class: String,
    pub depth: u32,
    pub group: Option<String>,
    /// It is needed in a fight, or holds something that is, and has no switch of its own.
    pub combat: bool,
    /// It is hidden or faded now.
    pub hidden: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct WidgetPage {
    widgets: Vec<Widget>,
    next: Option<u32>,
}

/// The controls on the screen now, each once. Pages are of one moment each, so what comes and goes meanwhile can be missing.
pub fn widgets(control: &Control) -> Answer<Vec<Widget>> {
    control.session(|connection| {
        let (mut all, mut from) = (Vec::<Widget>::new(), 0);
        loop {
            let offset = from.to_string();
            let words: &[&str] = if from == 0 { &["hud", "widgets"] } else { &["hud", "widgets", &offset] };
            let page: WidgetPage = connection.request(FEATURE, words)?.read(&SPEC)?;
            for widget in page.widgets {
                if !all.iter().any(|known| known.id == widget.id) {
                    all.push(widget);
                }
            }
            match page.next {
                Some(next) if next > from => from = next,
                Some(_) => return Err(SPEC.error(Failure::Protocol)),
                None => return Ok(all),
            }
        }
    })
}

/// Plays a line of a voice. False when nothing could be played.
pub fn say_something(control: &Control) -> Answer<bool> {
    #[derive(Deserialize)]
    struct Reply {
        #[serde(default)]
        played: bool,
    }
    Ok(control.call::<Reply>(FEATURE, &["voice", "test"])?.played)
}

/// Why the game's objects cannot be used, for the player.
pub fn explain(layer: &Layer) -> Option<String> {
    let text = |key: &str| t!(format!("desktop.engine.game.layer.{key}"));
    Some(match layer.state {
        LayerState::Off | LayerState::Ready | LayerState::Closing => return None,
        LayerState::Stopped => text("stopped"),
        LayerState::Waiting => text("waiting"),
        LayerState::Searching | LayerState::Entering => text("searching"),
        LayerState::Proving => text("proving"),
        LayerState::Limited | LayerState::Failed => {
            let key = if layer.state == LayerState::Limited { "limited" } else { "failed" };
            match &layer.missing {
                Some(missing) => format!("{}{}", text(key), t!("desktop.engine.game.layer.missing", missing = missing)),
                None => text(key),
            }
        }
    })
}

/// What a control is called: the words of the game's name for it, which has no other.
pub fn widget_label(widget: &Widget) -> String {
    let group = widget.group.as_deref().map(|group| format!("desktop.engine.game.hud.{group}"));
    let group = group.filter(|key| i18n::exists(key)).map(|key| t!(key));
    let name = if widget.name.is_empty() { &widget.class } else { &widget.name };
    match group {
        Some(group) => format!("{name} · {group}"),
        None => name.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::endfield::control_pipe::tests::{Answer as Reply, FakePipe};

    fn serve(state: &'static str) -> FakePipe {
        FakePipe::serve(move |request| {
            let words: Vec<&str> = request.arguments.iter().map(String::as_str).collect();
            Reply::Json(match words[..] {
                ["status"] => json!({ "ok": true, "state": state, "objects": true, "missing": "ProcessEvent",
                    "features": [{ "name": "picture", "busy": true, "failed": false, "problem": null },
                        { "name": "voice", "failed": false, "problem": "line 9: there is no tongue" },
                        { "name": "hud", "failed": true }, { "name": "ground", "failed": false }, { "name": "guests", "failed": false }] }),
                ["picture"] => json!({ "ok": true, "way": "component", "items": [
                    { "id": "bloom", "value": "off", "state": "held", "words": ["off"], "range": [0, 8] },
                    { "id": "fog", "value": "game", "state": "game", "usable": false },
                    { "id": "vignette", "value": "game", "state": "game", "usable": null },
                    { "id": "lens_flare", "value": "2", "state": "sleeping" }, { "id": "new_one", "state": "held" }] }),
                ["voice"] => json!({ "ok": true, "items": [{ "id": "language", "value": "ko", "state": "missing_pack" }],
                    "current": "zh", "installed": [{ "id": "zh", "culture": "Chinese" }, { "id": null, "culture": "x" }], "listed": true }),
                ["hud", "widgets"] => json!({ "ok": true, "next": 2, "widgets": [
                    { "id": "a|b", "name": "MiniMap", "class": "WBP_MiniMap_C", "depth": 1, "group": "minimap", "combat": false, "rule": null, "hidden": true },
                    { "id": "a|c", "name": "Hp", "class": "WBP_Hp_C", "group": null, "combat": true, "hidden": false }] }),
                ["hud", "widgets", "2"] => json!({ "ok": true, "next": null, "widgets": [{ "id": "a|c" }, { "id": "a|d" }] }),
                _ => json!({ "ok": false, "error": "not_found" }),
            })
        })
    }

    #[test]
    fn the_game_tells_what_came_of_each_setting() {
        let pipe = serve("ready");
        let look = look(&pipe.control(&SPEC)).unwrap().unwrap();
        let outcome = |field| look.outcomes.get(&field).copied();
        assert_eq!((outcome(EngineField::Bloom), outcome(EngineField::Vignette)), (Some(Outcome::Held), Some(Outcome::Game)));
        // `fog` of the picture, not that of the weather.
        assert!(look.lacks(EngineField::AllFog) && outcome(EngineField::Fog).is_none());
        assert_eq!((outcome(EngineField::LensFlare), outcome(EngineField::VoiceLanguage)), (Some(Outcome::Unknown), Some(Outcome::MissingPack)));
        assert_eq!((look.languages.as_deref(), look.language.as_deref()), (Some(&["zh".to_owned()][..]), Some("zh")));
        assert!(look.part("voice").unwrap().problem.is_some() && look.part("hud").unwrap().failed);
        // A part that has failed or has no settings is not asked.
        assert_eq!(pipe.requests(), ["game status", "game picture", "game voice"]);
        assert_eq!(explain(&look.layer), None);
    }

    #[test]
    fn nothing_is_asked_of_a_layer_that_is_not_ready() {
        let pipe = serve("limited");
        let look = look(&pipe.control(&SPEC)).unwrap().unwrap();
        assert!(look.outcomes.is_empty() && explain(&look.layer).unwrap().contains("ProcessEvent"));
        assert_eq!(pipe.requests(), ["game status"]);
    }

    #[test]
    fn controls_are_listed_page_by_page_and_once() {
        let pipe = serve("ready");
        let all = widgets(&pipe.control(&SPEC)).unwrap();
        assert_eq!(all.iter().map(|widget| widget.id.as_str()).collect::<Vec<_>>(), ["a|b", "a|c", "a|d"]);
        assert!(all[0].hidden && !all[0].combat && all[1].combat);
        assert!(widget_label(&all[0]).starts_with("MiniMap · "));
    }
}
