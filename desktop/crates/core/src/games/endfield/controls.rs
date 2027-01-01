//! The controls that loaded Mods declare, in the form the in-game window shows them. EFMR, EFF, SPF and the
//! engine of the importers fill the same shape. Every text comes from Mod authors and is shown as plain text.

use crate::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ControlSource {
    Efmr,
    Eff,
    Spf,
    /// The engine every importer shares.
    Xxmi,
}

/// What a control is to its runtime.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TargetKind {
    Key,
    /// A button or slider of a menu of a script.
    Button,
    Slider,
    Animation,
    /// A variable that script keys assign.
    Variable,
    /// An action or value of a Mod of EFF or SPF.
    Action,
    Value,
    /// A toggle group of a Mod of SPF.
    Group,
    /// An animation of SPF's that can also be held, sped up and wound.
    Track,
    /// A whole Mod of SPF.
    Program,
}

/// How the runtime finds a control again. Valid until its Mods are reloaded.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlTarget {
    pub source: ControlSource,
    pub(in crate::games) generation: Option<u32>,
    pub(in crate::games) kind: TargetKind,
    /// The menu or Mod before the control within it.
    pub(in crate::games) indices: Vec<u32>,
}

impl ControlTarget {
    /// A number that a script keeps, without a control of its own.
    pub fn is_variable(&self) -> bool {
        self.kind == TargetKind::Variable
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UseKind {
    Press,
    /// Starts it, or goes on after a pause.
    Play,
    Pause,
    /// Goes on where SPF was held; [`ControlItem::using`] makes this of `Play`.
    Resume,
    /// Ends it and gives back what it moved.
    Stop,
    /// To this second.
    Seek(f64),
    /// Steps a cycle backwards.
    Back,
    /// The second action of a button.
    Secondary,
    /// Gives a Mod its author's values again.
    Reset,
    Set(f64),
}

/// One use of a control.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlUse {
    pub target: ControlTarget,
    pub how: UseKind,
}

/// What a key does when pressed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KeyTrigger {
    #[default]
    Activate,
    Press,
    /// Works while it is held, so it cannot be used from outside the game.
    Hold,
    Toggle,
    Cycle,
    #[serde(other)]
    Other,
}

impl KeyTrigger {
    /// The name of its text below `settings.efmrKeys.types`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Activate => "activate",
            Self::Press => "press",
            Self::Hold => "hold",
            Self::Toggle => "toggle",
            Self::Cycle => "cycle",
            Self::Other => "other",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum ControlKind {
    #[serde(rename_all = "camelCase")]
    Key {
        /// The keys that do the same in the game.
        chords: Vec<String>,
        trigger: KeyTrigger,
        steps: Option<u32>,
        /// The step last used.
        current: Option<u32>,
        /// Nothing when the runtime does not tell.
        on: Option<bool>,
        /// It can also step back.
        back: bool,
    },
    #[serde(rename_all = "camelCase")]
    Button {
        /// `= 2` for one that assigns a value and has no name of its own.
        detail: String,
        primary: bool,
        secondary: bool,
        /// Every value it would assign is in place. Nothing when it assigns none.
        selected: Option<bool>,
    },
    /// One of several named states.
    Choice {
        /// The keys that step through it in the game.
        chords: Vec<String>,
        options: Vec<String>,
        current: usize,
    },
    #[serde(rename_all = "camelCase")]
    Slider { value: f64, min: f64, max: f64, step: Option<f64> },
    Animation {
        active: bool,
        paused: bool,
        speed: f64,
        group: String,
        /// The place in it and its length in seconds, where the runtime tells them and takes `Seek`.
        #[serde(default)]
        place: Option<(f64, f64)>,
        /// It can be ended with `Stop`.
        #[serde(default)]
        stops: bool,
    },
    /// A value without both bounds.
    #[serde(rename_all = "camelCase")]
    Number { value: f64, min: Option<f64>, max: Option<f64>, step: Option<f64> },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlItem {
    pub label: String,
    #[serde(flatten)]
    pub kind: ControlKind,
    /// Not while its Mod is inactive or every Mod is hidden.
    pub enabled: bool,
    /// The menu of the script it is in.
    pub menu: Option<String>,
    /// The titles of the part of its Mod it is in, from the outside.
    #[serde(default)]
    pub section: Vec<String>,
    pub target: ControlTarget,
}

impl ControlItem {
    pub fn using(&self, how: UseKind) -> ControlUse {
        let is_held = matches!(self.kind, ControlKind::Animation { active: true, paused: true, .. });
        let how = if is_held && self.target.kind == TargetKind::Track && how == UseKind::Play { UseKind::Resume } else { how };
        ControlUse { target: self.target.clone(), how }
    }
}

/// The controls of one Mod.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ControlGroup {
    pub id: String,
    pub title: String,
    pub items: Vec<ControlItem>,
    /// The Mod itself, where its runtime takes `Reset`, `Pause` and `Resume` for it.
    pub whole: Option<ControlTarget>,
    /// The folder of its manifest, where there is `whole`.
    pub folder: Option<PathBuf>,
    pub paused: bool,
    /// Something is not as its author made it. Nothing where the runtime does not tell.
    pub changed: Option<bool>,
    /// It is on somebody in the scene. Nothing where the runtime does not tell.
    pub present: Option<bool>,
}
