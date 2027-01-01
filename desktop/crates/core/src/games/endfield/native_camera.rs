//! The free camera of EFMR, `efmr-camera.ini`, of SPF, whose [`CameraProfile`] is in `pak::spf::camera`, and of the
//! importers' engine, `engine::camera`: flight and the global field of view, depth of field and keyframes.
//!
//! Without its file EFMR leaves all of it off. Keys the page does not show, such as other speeds, and comments stay
//! as written. The rules follow `native/efmr/src/game/camera_settings.cpp`.

use std::{collections::BTreeMap, fmt};

use super::{
    efmr_camera_pad::{CameraPad, PadField},
    runtime_version::{Version, at_least},
    settings_file::{self, Contents, Document, Extent},
};
use crate::{
    install::mi_forks::{Replacement, write_atomic},
    prelude::*,
    support::js,
};

const FILE: &str = "efmr-camera.ini";
const SECTION: &str = "[camera]";
/// The keys offered for the two actions that turn the camera on.
const SWITCH_KEYS: &[&str] = &["off", "f6", "f7", "f8", "f9"];

/// What differs between the runtimes that have this camera.
pub struct CameraProfile {
    /// Whether the runtime of this version reads an entry.
    pub(in crate::games) has: fn(CameraField, Option<&str>) -> bool,
    /// Its value for an entry a file leaves out.
    pub(in crate::games) default: fn(CameraField) -> CameraValue,
    /// A value as the runtime reads it, or nothing when it would refuse it.
    pub(in crate::games) parse: fn(CameraField, &CameraValue) -> Option<CameraValue>,
    /// A key as it is written, or nothing when the runtime refuses it for the action.
    pub(in crate::games) key: fn(CameraAction, &str) -> Option<String>,
    /// Turning the camera on makes the file, which means off while it is missing.
    pub(in crate::games) needs_file: bool,
    pub(in crate::games) load: fn(&Path) -> Loaded,
    /// Writes the changed entries. `every` gives the current value of an entry for a new file.
    pub(in crate::games) save: SaveCamera,
    /// The group of its messages.
    pub(in crate::games) texts: &'static str,
    /// Another key in the same file, with its name. The runtime refuses one that is there twice.
    pub(in crate::games) beside: fn(&Path) -> Option<(String, String)>,
    /// What messages call an action and a key.
    pub(in crate::games) names: (fn(CameraAction) -> String, fn(&str) -> String),
}

pub(in crate::games) type SaveCamera =
    fn(&Path, &[(CameraField, CameraValue)], every: &dyn Fn(CameraField) -> CameraValue) -> Result<()>;

/// The camera's part of a file.
pub(in crate::games) enum Loaded {
    Missing,
    /// Something in it cannot be read back.
    Unusable,
    /// Names and values, each name once.
    Entries(Vec<(String, String)>),
}

pub static EFMR: CameraProfile = CameraProfile {
    has: |field, version| {
        let is_ours =
            !OF_SPF.contains(&field) && field != CameraField::Action(CameraAction::Freeze) && !field.is_of_importers();
        is_ours && field.feature().is_none_or(|feature| at_least(version, feature.since()))
    },
    default: CameraField::default_value,
    parse: CameraField::parse,
    key: |action, key| match action.choices() {
        Some(choices) => choices.contains(&key).then(|| key.to_owned()),
        None => (key == "off" || is_accepted_key(key)).then(|| key.to_owned()),
    },
    needs_file: true,
    load,
    save,
    texts: "backend.efmr",
    beside: |_| None,
    names: (|action| action.name().to_owned(), key_label),
};

fn key_label(key: &str) -> String {
    const LABELS: [(&str, &str); 7] = [
        ("prior", "Page Up"),
        ("next", "Page Down"),
        ("subtract", "Num -"),
        ("add", "Num +"),
        ("insert", "Insert"),
        ("end", "End"),
        ("delete", "Delete"),
    ];
    LABELS.iter().find(|label| label.0 == key).map_or_else(|| key.to_uppercase(), |label| label.1.to_owned())
}

/// Settings that a runtime reads from some version on. A key it does not know makes the whole file
/// invalid there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CameraFeature {
    /// Depth of field.
    Dof,
    /// Keyframes.
    Path,
    Pad,
    /// The dolly zoom between keyframes.
    Dolly,
    /// A move around a subject, of the importers' engine.
    Shot,
}

impl CameraFeature {
    pub const ALL: [Self; 5] = [Self::Dof, Self::Path, Self::Pad, Self::Dolly, Self::Shot];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Dof => "dof",
            Self::Path => "path",
            Self::Pad => "pad",
            Self::Dolly => "dolly",
            Self::Shot => "shot",
        }
    }

    const fn since(self) -> Version {
        match self {
            Self::Dof => [1, 1, 0, 254],
            Self::Path => [1, 1, 0, 255],
            Self::Pad => [1, 1, 0, 261],
            Self::Dolly => [1, 1, 0, 262],
            // EFMR has none.
            Self::Shot => [u32::MAX; 4],
        }
    }

    /// The switch without which its actions have no keys.
    const fn switch(self) -> Option<CameraField> {
        match self {
            Self::Dof => Some(CameraField::Dof),
            Self::Path => Some(CameraField::Path),
            Self::Shot => Some(CameraField::Shot),
            _ => None,
        }
    }
}

/// What a key of the keyboard does. No two actions can share one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CameraAction {
    Forward,
    Back,
    Left,
    Right,
    Up,
    Down,
    RollLeft,
    RollRight,
    Fast,
    Reset,
    Hold,
    Toggle,
    FocusCloser,
    FocusFarther,
    BlurLess,
    BlurMore,
    PathAdd,
    PathPlay,
    PathClear,
    /// Holds the game still, of SPF's.
    Freeze,
    /// The rest is of the importers' engine.
    Slow,
    TurnLeft,
    TurnRight,
    TurnUp,
    TurnDown,
    ZoomIn,
    ZoomOut,
    PathSave,
    PathLoad,
    Shot,
    /// A quarter of the way around the character.
    Around,
    /// Keeps the characters on screen in their pose while the game goes on.
    FreezePose,
}

impl CameraAction {
    pub const ALL: [Self; 32] = [
        Self::Forward,
        Self::Back,
        Self::Left,
        Self::Right,
        Self::Up,
        Self::Down,
        Self::RollLeft,
        Self::RollRight,
        Self::Fast,
        Self::Reset,
        Self::Hold,
        Self::Toggle,
        Self::FocusCloser,
        Self::FocusFarther,
        Self::BlurLess,
        Self::BlurMore,
        Self::PathAdd,
        Self::PathPlay,
        Self::PathClear,
        Self::Freeze,
        Self::Slow,
        Self::TurnLeft,
        Self::TurnRight,
        Self::TurnUp,
        Self::TurnDown,
        Self::ZoomIn,
        Self::ZoomOut,
        Self::PathSave,
        Self::PathLoad,
        Self::Shot,
        Self::Around,
        Self::FreezePose,
    ];

    const fn is_of_importers(self) -> bool {
        use CameraAction::*;
        matches!(
            self,
            Slow | TurnLeft | TurnRight | TurnUp | TurnDown | ZoomIn | ZoomOut | PathSave | PathLoad | Shot | Around | FreezePose
        )
    }

    /// The name in the file, and of its text below `settings.efmrKeys.camera`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Forward => "forward",
            Self::Back => "back",
            Self::Left => "left",
            Self::Right => "right",
            Self::Up => "up",
            Self::Down => "down",
            Self::RollLeft => "roll_left",
            Self::RollRight => "roll_right",
            Self::Fast => "fast",
            Self::Reset => "reset",
            Self::Hold => "hold",
            Self::Toggle => "toggle",
            Self::FocusCloser => "focus_closer",
            Self::FocusFarther => "focus_farther",
            Self::BlurLess => "blur_less",
            Self::BlurMore => "blur_more",
            Self::PathAdd => "path_add",
            Self::PathPlay => "path_play",
            Self::PathClear => "path_clear",
            Self::Freeze => "freeze",
            Self::Slow => "slow",
            Self::TurnLeft => "turn_left",
            Self::TurnRight => "turn_right",
            Self::TurnUp => "turn_up",
            Self::TurnDown => "turn_down",
            Self::ZoomIn => "zoom_in",
            Self::ZoomOut => "zoom_out",
            Self::PathSave => "path_save",
            Self::PathLoad => "path_load",
            Self::Shot => "shot_key",
            Self::Around => "around",
            Self::FreezePose => "freeze_pose",
        }
    }

    pub const fn default_key(self) -> &'static str {
        match self {
            Self::Forward => "w",
            Self::Back => "s",
            Self::Left => "a",
            Self::Right => "d",
            Self::Up => "space",
            Self::Down => "control",
            Self::RollLeft => "q",
            Self::RollRight => "e",
            Self::Fast => "shift",
            Self::Reset => "home",
            Self::Hold => "f6",
            Self::Toggle => "off",
            Self::FocusCloser => "prior",
            Self::FocusFarther => "next",
            Self::BlurLess => "subtract",
            Self::BlurMore => "add",
            Self::PathAdd => "insert",
            Self::PathPlay => "end",
            Self::PathClear => "delete",
            _ => "off",
        }
    }

    /// The group that must be on for the action to have its key.
    pub const fn feature(self) -> Option<CameraFeature> {
        match self {
            Self::FocusCloser | Self::FocusFarther | Self::BlurLess | Self::BlurMore => Some(CameraFeature::Dof),
            Self::PathAdd | Self::PathPlay | Self::PathClear | Self::PathSave | Self::PathLoad => {
                Some(CameraFeature::Path)
            }
            Self::Shot => Some(CameraFeature::Shot),
            _ => None,
        }
    }

    /// The only keys offered for the actions that turn the camera on. The others take any key.
    pub const fn choices(self) -> Option<&'static [&'static str]> {
        match self {
            Self::Hold | Self::Toggle => Some(SWITCH_KEYS),
            _ => None,
        }
    }

    /// Whether scripts and shortcuts on the same key take it. Movement keys respond beside them.
    pub(in crate::games) const fn gives_way(self) -> bool {
        self.feature().is_some() || self.choices().is_some() || matches!(self, Self::Freeze)
    }
}

impl fmt::Display for CameraAction {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

/// An entry of the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CameraField {
    Enabled,
    Action(CameraAction),
    PadToggle,
    Follow,
    /// `off` for the game's own, or degrees.
    Fov,
    MoveSpeed,
    MouseTurn,
    Dof,
    /// `auto` or metres.
    DofFocus,
    DofNear,
    DofFar,
    DofBand,
    Path,
    PathSegment,
    PathLoop,
    PathEase,
    Pad(PadField),
    /// `normal` or `dolly_zoom`.
    PathMode,
    PathSubjectDistance,
    PathTargetFov,
    /// Degrees each second, with the right stick.
    TurnSpeed,
    RollSpeed,
    /// How much one step of the wheel changes the field of view.
    WheelZoom,
    /// Seconds the camera takes to follow, 0 for at once.
    Smooth,
    /// The f-number.
    DofAperture,
    /// What is in front of the focus blurs, too.
    DofForeground,
    /// The rest is of the importers' engine. The view turns with the game's camera.
    TurnWithGame,
    InvertY,
    /// 0 to 1.
    Smoothing,
    /// Metres from the game's camera, or `off`.
    MaxDistance,
    /// Degrees from its direction, or `off`.
    MaxTurn,
    /// Degrees added to the field of view, or `off`.
    FovOffset,
    /// The camera takes a gamepad at all.
    PadOn,
    /// `off`, `orbit`, `crane` or `truck`.
    Shot,
    ShotSpeed,
    /// 0 until it is stopped.
    ShotSeconds,
    ShotHeight,
    SubjectDistance,
    /// What the game does without while the camera flies: `on` for everything, `keys` or `off`.
    TakeInput,
    /// 0 to 1, as if it were held by hand.
    Shake,
    /// When characters stay whole though the camera comes close: `off`, `camera` or `on`.
    NoFade,
}

/// The entries of a file without the groups, in the order of a new one.
const BASE: [CameraField; 8] = [
    CameraField::Enabled,
    CameraField::Action(CameraAction::Toggle),
    CameraField::PadToggle,
    CameraField::Action(CameraAction::Hold),
    CameraField::Follow,
    CameraField::Fov,
    CameraField::MoveSpeed,
    CameraField::MouseTurn,
];
const OF_GROUPS: [CameraField; 12] = [
    CameraField::Dof,
    CameraField::DofFocus,
    CameraField::DofNear,
    CameraField::DofFar,
    CameraField::DofBand,
    CameraField::Path,
    CameraField::PathSegment,
    CameraField::PathLoop,
    CameraField::PathEase,
    CameraField::PathMode,
    CameraField::PathSubjectDistance,
    CameraField::PathTargetFov,
];

const OF_SPF: [CameraField; 6] = [
    CameraField::TurnSpeed,
    CameraField::RollSpeed,
    CameraField::WheelZoom,
    CameraField::Smooth,
    CameraField::DofAperture,
    CameraField::DofForeground,
];

const OF_IMPORTERS: [CameraField; 15] = [
    CameraField::TurnWithGame,
    CameraField::InvertY,
    CameraField::Smoothing,
    CameraField::MaxDistance,
    CameraField::MaxTurn,
    CameraField::FovOffset,
    CameraField::PadOn,
    CameraField::Shot,
    CameraField::ShotSpeed,
    CameraField::ShotSeconds,
    CameraField::ShotHeight,
    CameraField::SubjectDistance,
    CameraField::TakeInput,
    CameraField::Shake,
    CameraField::NoFade,
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CameraValue {
    Number(f64),
    /// A key, `on`, `off` or the like.
    Word(String),
}

impl From<f64> for CameraValue {
    fn from(value: f64) -> Self {
        Self::Number(value)
    }
}

impl From<bool> for CameraValue {
    fn from(on: bool) -> Self {
        Self::Word(if on { "on" } else { "off" }.into())
    }
}

impl From<&str> for CameraValue {
    fn from(word: &str) -> Self {
        Self::Word(word.into())
    }
}

impl CameraValue {
    /// As the file writes it.
    pub(in crate::games) fn text(&self) -> String {
        match self {
            Self::Number(number) => js::number((number * 1000.).round() / 1000.),
            Self::Word(word) => word.clone(),
        }
    }

    /// The number, when it is above `low` and at most `high`.
    fn within(&self, low: f64, high: f64) -> Option<Self> {
        let number = match self {
            Self::Number(number) => *number,
            Self::Word(word) => {
                let decimal = word.bytes().all(|byte| byte.is_ascii_digit() || byte == b'.');
                word.parse().ok().filter(|_| decimal)?
            }
        };
        (number > low && number <= high).then_some(Self::Number(number))
    }

    fn at_least(&self, low: f64, high: f64) -> Option<Self> {
        self.within(0., high).filter(|value| matches!(value, Self::Number(number) if *number >= low))
    }

    /// Both ends count, and so do numbers below zero.
    pub(in crate::games) fn between(&self, low: f64, high: f64) -> Option<Self> {
        let number = match self {
            Self::Number(number) => *number,
            Self::Word(word) => word.parse().ok()?,
        };
        (low..=high).contains(&number).then_some(Self::Number(number))
    }

    pub(in crate::games) fn one_of(&self, words: &[&str]) -> Option<Self> {
        matches!(self, Self::Word(word) if words.contains(&word.as_str())).then(|| self.clone())
    }
}

impl CameraField {
    fn all() -> impl Iterator<Item = Self> {
        let switches = |action: &CameraAction| action.choices().is_some();
        BASE.into_iter()
            .chain(OF_GROUPS)
            .chain(OF_SPF)
            .chain(OF_IMPORTERS)
            .chain(PadField::ALL.map(Self::Pad))
            .chain(CameraAction::ALL.into_iter().filter(move |action| !switches(action)).map(Self::Action))
    }

    /// Only the engine of the importers has it.
    pub(in crate::games) fn is_of_importers(self) -> bool {
        OF_IMPORTERS.contains(&self) || matches!(self, Self::Action(action) if action.is_of_importers())
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::all().find(|field| field.name() == name)
    }

    /// The name in the file, and of its text below `settings.efmr.camera`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Enabled => "enabled",
            Self::Action(action) => action.name(),
            Self::PadToggle => "pad_toggle",
            Self::Follow => "follow",
            Self::Fov => "fov",
            Self::MoveSpeed => "move_speed",
            Self::MouseTurn => "mouse_turn",
            Self::Dof => "dof",
            Self::DofFocus => "dof_focus",
            Self::DofNear => "dof_near",
            Self::DofFar => "dof_far",
            Self::DofBand => "dof_band",
            Self::Path => "path",
            Self::PathSegment => "path_segment",
            Self::PathLoop => "path_loop",
            Self::PathEase => "path_ease",
            Self::Pad(field) => field.name(),
            Self::PathMode => "path_mode",
            Self::PathSubjectDistance => "path_subject_distance",
            Self::PathTargetFov => "path_target_fov",
            Self::TurnSpeed => "turn_speed",
            Self::RollSpeed => "roll_speed",
            Self::WheelZoom => "wheel_zoom",
            Self::Smooth => "smooth",
            Self::DofAperture => "dof_aperture",
            Self::DofForeground => "dof_foreground",
            Self::TurnWithGame => "turn_with_game",
            Self::InvertY => "mouse_invert_y",
            Self::Smoothing => "smoothing",
            Self::MaxDistance => "max_distance",
            Self::MaxTurn => "max_turn",
            Self::FovOffset => "fov_offset",
            Self::PadOn => "pad",
            Self::Shot => "shot",
            Self::ShotSpeed => "shot_speed",
            Self::ShotSeconds => "shot_seconds",
            Self::ShotHeight => "shot_height",
            Self::SubjectDistance => "subject_distance",
            Self::TakeInput => "take_input",
            Self::Shake => "shake",
            Self::NoFade => "no_fade",
        }
    }

    pub const fn feature(self) -> Option<CameraFeature> {
        match self {
            Self::Action(action) => action.feature(),
            Self::Dof | Self::DofFocus | Self::DofNear | Self::DofFar | Self::DofBand | Self::DofAperture
            | Self::DofForeground => Some(CameraFeature::Dof),
            Self::Path | Self::PathSegment | Self::PathLoop | Self::PathEase => Some(CameraFeature::Path),
            Self::Pad(_) => Some(CameraFeature::Pad),
            Self::PathMode | Self::PathSubjectDistance | Self::PathTargetFov => Some(CameraFeature::Dolly),
            Self::Shot | Self::ShotSpeed | Self::ShotSeconds | Self::ShotHeight | Self::SubjectDistance => {
                Some(CameraFeature::Shot)
            }
            _ => None,
        }
    }

    /// EFMR's value for an entry a file leaves out, and SPF's for most.
    pub(in crate::games) fn default_value(self) -> CameraValue {
        match self {
            Self::Enabled | Self::PadToggle | Self::PathEase => true.into(),
            Self::Follow | Self::Fov | Self::Dof | Self::Path | Self::PathLoop => false.into(),
            Self::Action(action) => action.default_key().into(),
            Self::Pad(field) => field.default_value().into(),
            Self::MoveSpeed | Self::PathSegment => 3.0.into(),
            Self::MouseTurn => 0.1.into(),
            Self::DofFocus => "auto".into(),
            Self::DofNear => 0.0.into(),
            Self::DofFar => 4.0.into(),
            Self::DofBand => 0.25.into(),
            Self::PathMode => "normal".into(),
            Self::PathSubjectDistance => 5.0.into(),
            Self::PathTargetFov => 35.0.into(),
            Self::TurnSpeed => 120.0.into(),
            Self::RollSpeed => 45.0.into(),
            Self::WheelZoom => 1.1.into(),
            Self::Smooth => 0.15.into(),
            Self::DofAperture => 2.8.into(),
            Self::DofForeground => false.into(),
            Self::TurnWithGame => true.into(),
            Self::InvertY | Self::MaxTurn | Self::FovOffset | Self::PadOn | Self::Shot => false.into(),
            Self::Smoothing | Self::ShotSeconds => 0.0.into(),
            Self::MaxDistance => 8.0.into(),
            Self::ShotSpeed => 15.0.into(),
            Self::ShotHeight => 1.2.into(),
            Self::SubjectDistance => 4.0.into(),
            Self::TakeInput => true.into(),
            Self::Shake => 0.0.into(),
            Self::NoFade => false.into(),
        }
    }

    /// An action that takes any key. The names of keys depend on the keyboard layout, so one that is in
    /// the file is taken as written and left to the runtime.
    fn free_action(self) -> Option<CameraAction> {
        match self {
            Self::Action(action) if action.choices().is_none() => Some(action),
            _ => None,
        }
    }

    /// The value as the runtime reads it, or nothing when it would refuse it.
    pub(in crate::games) fn parse(self, value: &CameraValue) -> Option<CameraValue> {
        const SWITCH: [&str; 2] = ["on", "off"];
        match self {
            Self::Enabled | Self::PadToggle | Self::Follow | Self::Dof | Self::Path | Self::PathLoop | Self::PathEase
            | Self::DofForeground | Self::TurnWithGame | Self::InvertY | Self::PadOn => value.one_of(&SWITCH),
            Self::Smoothing | Self::Shake => value.between(0., 1.),
            Self::TakeInput => value.one_of(&["on", "keys", "off"]),
            Self::NoFade => value.one_of(&["off", "camera", "on"]),
            Self::MaxDistance => value.one_of(&["off"]).or_else(|| value.between(0.1, 1000.)),
            Self::MaxTurn => value.one_of(&["off"]).or_else(|| value.between(1., 180.)),
            Self::FovOffset => value.one_of(&["off"]).or_else(|| value.between(-90., 90.)),
            Self::Shot => value.one_of(&["off", "orbit", "crane", "truck"]),
            Self::ShotSpeed => value.between(-360., 360.),
            Self::ShotSeconds => value.between(0., 600.),
            Self::ShotHeight => value.between(0., 10.),
            Self::SubjectDistance => value.between(0.1, 1000.),
            Self::Action(_) => match value {
                CameraValue::Word(word) if !word.is_empty() && !word.contains(char::is_whitespace) => {
                    Some(key_name(word).into())
                }
                _ => None,
            },
            Self::Fov => value.one_of(&["off"]).or_else(|| value.within(10., 150.)),
            Self::MoveSpeed => value.within(0., 1000.),
            Self::MouseTurn => value.within(0., 10.),
            Self::DofFocus => value.one_of(&["auto"]).or_else(|| value.at_least(0.1, 1000.)),
            // Zero counts here.
            Self::DofNear | Self::DofFar => match value {
                CameraValue::Number(0.) => Some(0.0.into()),
                CameraValue::Word(word) if word == "0" => Some(0.0.into()),
                value => value.within(0., 10.),
            },
            Self::DofBand => value.within(0., 1.),
            Self::PathSegment => value.at_least(0.2, 60.),
            Self::PathMode => value.one_of(&["normal", "dolly_zoom"]),
            Self::PathSubjectDistance => value.at_least(0.1, 1000.),
            Self::PathTargetFov => value.at_least(1., 150.),
            Self::TurnSpeed | Self::RollSpeed | Self::Smooth => match value {
                CameraValue::Number(0.) => Some(0.0.into()),
                CameraValue::Word(word) if word == "0" => Some(0.0.into()),
                value => value.within(0., if self == Self::Smooth { 5. } else { 720. }),
            },
            Self::WheelZoom => value.at_least(1., 10.),
            Self::DofAperture => value.at_least(1., 22.),
            Self::Pad(field) => match value {
                CameraValue::Word(word) if field.accepts(word) => Some(value.clone()),
                _ => None,
            },
        }
    }
}

impl fmt::Display for CameraField {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

impl Serialize for CameraField {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

impl<'de> Deserialize<'de> for CameraField {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        Self::from_name(&name).ok_or_else(|| serde::de::Error::custom(format!("unknown camera setting {name}")))
    }
}

fn key_name(key: &str) -> &str {
    key.strip_prefix("vk_").unwrap_or(key)
}

/// Keys the runtime takes for an action, `native/efmr/src/script/virtual_key.cpp`. F10 is left out
/// because it reloads. Other characters of the keyboard layout are left to those who edit the file.
fn is_accepted_key(key: &str) -> bool {
    const NAMED: &[&str] = &[
        "add", "subtract", "multiply", "divide", "decimal", "up", "down", "left", "right", "prior", "next", "home",
        "end", "insert", "delete", "space", "return", "back", "tab", "escape", "shift", "control", "alt", "oem_2",
        "oem_5", "lbutton", "rbutton", "mbutton", "xbutton1", "xbutton2",
    ];
    let numbered = |prefix: &str, last: u32| (0..=last).any(|number| key == format!("{prefix}{number}"));
    let letter = key.len() == 1 && key.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit());
    letter || NAMED.contains(&key) || numbered("numpad", 9) || numbered("f", 24) && key != "f0" && key != "f10"
}

fn failure(key: &str) -> Error {
    anyhow::anyhow!(t!(format!("backend.efmr.{key}")))
}

struct Current {
    values: Values,
    /// The keys the file gives to actions.
    bound: Bound,
    /// Nothing is read from a file.
    missing: bool,
}

type Values = BTreeMap<CameraField, CameraValue>;
type Bound = BTreeMap<CameraAction, String>;

fn pad_of(values: &Values) -> Option<CameraPad> {
    CameraPad::new(|field| values.get(&CameraField::Pad(field)).map(CameraValue::text))
}

/// The lines of EFMR's file, which it refuses as a whole for one it does not know.
fn document(root: &Path) -> std::result::Result<Option<Document>, ()> {
    let lines = match settings_file::read(&root.join(FILE)) {
        Contents::Missing => return Ok(None),
        Contents::Unusable => return Err(()),
        Contents::Lines(lines) => lines,
    };
    let mut document = Document::default();
    for entry in settings_file::entries(&lines, SECTION).ok_or(())? {
        let is_pad = entry.name.to_lowercase().starts_with("pad_");
        let Some(field) = CameraField::from_name(entry.name) else {
            if is_pad {
                return Err(());
            }
            continue;
        };
        // The runtime refuses a file that names an entry twice.
        if EFMR.knows(field) {
            document.positions.insert(entry.name.to_owned(), entry.line).map_or(Ok(()), |_| Err(()))?;
        }
    }
    document.lines = lines;
    Ok(Some(document))
}

fn load(root: &Path) -> Loaded {
    let document = match document(root) {
        Ok(None) => return Loaded::Missing,
        Ok(Some(document)) => document,
        Err(()) => return Loaded::Unusable,
    };
    let entries = settings_file::entries(&document.lines, SECTION).unwrap_or_default();
    let known = entries.into_iter().filter(|entry| document.positions.contains_key(entry.name));
    Loaded::Entries(known.map(|entry| (entry.name.to_owned(), entry.value.to_owned())).collect())
}

fn save(root: &Path, changes: &[(CameraField, CameraValue)], every: &dyn Fn(CameraField) -> CameraValue) -> Result<()> {
    let text = if let Some(mut document) = document(root).map_err(|()| failure("cameraProtected"))? {
        for (field, value) in changes {
            document.set(field.name(), &value.text(), Extent::Word);
        }
        document.text()
    } else {
        let added = changes.iter().map(|change| change.0).filter(|field| !BASE.contains(field));
        let entries = BASE.into_iter().chain(added).map(|field| (field.name(), every(field).text()));
        settings_file::new_text(SECTION, entries)
    };
    if text.len() > settings_file::MAX_BYTES {
        return Err(failure("cameraTooLarge"));
    }
    write_atomic(&root.join(FILE), Some(text.as_bytes())).map_err(|error| {
        warn!("{FILE}: {error:#}");
        failure("cameraWriteFailed")
    })
}

/// A shot is on with any word but `off`.
fn is_on(values: &Values, field: CameraField) -> bool {
    values.get(&field).is_some_and(|value| *value != false.into())
}

/// On a new installation the camera is available from the keyboard and gamepad.
pub(super) fn initial_settings() -> Replacement {
    let entries = BASE.map(|field| {
        let value = match field {
            CameraField::Action(CameraAction::Toggle) => "f7".into(),
            CameraField::MoveSpeed => "10".into(),
            _ => field.default_value().text(),
        };
        (field.name(), value)
    });
    Replacement::write(FILE, settings_file::new_text(SECTION, entries).into_bytes())
}

/// The camera as the installed runtime reads it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CameraSettings {
    /// The file holds something the manager does not know. There are no values and none can be written.
    pub read_only: bool,
    /// Without the file only `Enabled` can be changed.
    pub exists: bool,
    values: Values,
    /// The groups the runtime reads, with why one that is off cannot be turned on.
    features: BTreeMap<CameraFeature, Option<String>>,
}

impl CameraSettings {
    /// Nothing for an entry of a newer runtime.
    pub fn get(&self, field: CameraField) -> Option<&CameraValue> {
        self.values.get(&field)
    }
    pub fn is_on(&self, field: CameraField) -> bool {
        is_on(&self.values, field)
    }
    /// The value of an entry that is a number now, not `off` or `auto`.
    pub fn number(&self, field: CameraField) -> Option<f64> {
        match self.get(field) {
            Some(CameraValue::Number(number)) => Some(*number),
            _ => None,
        }
    }
    pub fn word(&self, field: CameraField) -> Option<&str> {
        match self.get(field) {
            Some(CameraValue::Word(word)) => Some(word),
            _ => None,
        }
    }
    pub fn has(&self, feature: CameraFeature) -> bool {
        self.features.contains_key(&feature)
    }
    /// Why a group cannot be turned on.
    pub fn blocked(&self, feature: CameraFeature) -> Option<&str> {
        self.features.get(&feature)?.as_deref()
    }
}

/// The key of an action, and whether its group is on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::games) struct CameraKey {
    pub key: String,
    pub active: bool,
}

/// The camera as the page of all keys needs it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::games) struct CameraKeys {
    pub read_only: bool,
    pub exists: bool,
    pub enabled: bool,
    pub pad_toggle: bool,
    /// The actions the runtime knows.
    pub actions: BTreeMap<CameraAction, CameraKey>,
    /// Nothing for a runtime whose gamepad bindings are fixed.
    pub pad: Option<CameraPad>,
}

impl CameraProfile {
    fn failure(&self, key: &str) -> Error {
        anyhow::anyhow!(t!(format!("{}.{key}", self.texts)))
    }

    /// Whether some version of the runtime has an entry.
    fn knows(&self, field: CameraField) -> bool {
        (self.has)(field, Some("65535.0.0.0"))
    }

    fn default_key(&self, action: CameraAction) -> String {
        (self.default)(CameraField::Action(action)).text()
    }

    /// Nothing when the shown entries or the layout of the file cannot be read back.
    fn read(&self, root: &Path) -> Option<Current> {
        let shown = |field: &CameraField| self.knows(*field) && field.free_action().is_none();
        let mut values: Values = CameraField::all().filter(shown).map(|field| (field, (self.default)(field))).collect();
        let entries = match (self.load)(root) {
            Loaded::Missing => {
                if self.needs_file {
                    values.insert(CameraField::Enabled, false.into());
                    // Turning the camera on writes a key for it, or only a gamepad could.
                    values.insert(CameraField::Action(CameraAction::Toggle), "f7".into());
                }
                return Some(Current { values, bound: Bound::new(), missing: true });
            }
            Loaded::Unusable => return None,
            Loaded::Entries(entries) => entries,
        };
        let mut bound = Bound::new();
        for (name, value) in entries {
            let Some(field) = CameraField::from_name(&name).filter(|field| self.knows(*field)) else { continue };
            if let CameraField::Action(action) = field {
                bound.insert(action, key_name(&value).to_owned());
            }
            if field.free_action().is_none() {
                values.insert(field, (self.parse)(field, &value.as_str().into())?);
            }
        }
        pad_of(&values)?;
        Some(Current { values, bound, missing: false })
    }

    fn key_of(&self, action: CameraAction, values: &Values, bound: &Bound) -> String {
        match action.choices() {
            Some(_) => values.get(&CameraField::Action(action)).map(CameraValue::text).unwrap_or_default(),
            None => bound.get(&action).cloned().unwrap_or_else(|| self.default_key(action)),
        }
    }

    /// The keys of the actions that have one. Those of a group count only while it is on.
    fn bindings(&self, values: &Values, bound: &Bound) -> Bound {
        let keyed = |action: &CameraAction| {
            let switch = action.feature().and_then(CameraFeature::switch);
            self.knows(CameraField::Action(*action)) && switch.is_none_or(|switch| is_on(values, switch))
        };
        CameraAction::ALL.into_iter().filter(keyed).map(|action| (action, self.key_of(action, values, bound))).collect()
    }

    /// Why a group cannot be turned on: the first of its keys that another action has.
    fn feature_conflict(
        &self,
        feature: CameraFeature,
        values: &Values,
        bound: &Bound,
        beside: Option<&(String, String)>,
    ) -> Option<String> {
        let (name, label) = self.names;
        let mut values = values.clone();
        values.insert(feature.switch()?, true.into());
        let keys = self.bindings(&values, bound);
        let own = keys.iter().filter(|(action, key)| action.feature() == Some(feature) && *key != "off");
        own.into_iter().find_map(|(action, key)| {
            let other = keys.iter().find(|(other, taken)| *other != action && *taken == key);
            let other = other.map(|(other, _)| name(*other));
            let other = other.or_else(|| Some(beside?.0.clone()).filter(|_| beside.is_some_and(|beside| beside.1 == *key)))?;
            Some(t!(
                format!("{}.cameraFeatureKeyTaken", self.texts),
                feature = t!(format!("backend.efmr.cameraFeatures.{}", feature.name())),
                key = label(key),
                action = name(*action),
                other = other,
            ))
        })
    }

    pub fn settings(&self, root: &Path, version: Option<&str>) -> CameraSettings {
        let Some(Current { mut values, bound, missing }) = self.read(root) else {
            return CameraSettings { read_only: true, ..Default::default() };
        };
        let reads = |feature: &CameraFeature| {
            let of_it = |field: &CameraField| field.feature() == Some(*feature) && (self.has)(*field, version);
            CameraField::all().any(|field| of_it(&field))
        };
        let beside = (self.beside)(root);
        let features = CameraFeature::ALL.into_iter().filter(reads).map(|feature| {
            let off = feature.switch().is_some_and(|switch| !is_on(&values, switch));
            (feature, off.then(|| self.feature_conflict(feature, &values, &bound, beside.as_ref())).flatten())
        });
        let features = features.collect();
        // The page of the camera shows these beside those that turn it on.
        for action in [CameraAction::Freeze, CameraAction::FreezePose, CameraAction::Around] {
            values.insert(CameraField::Action(action), self.key_of(action, &values, &bound).as_str().into());
        }
        values.retain(|field, _| (self.has)(*field, version));
        CameraSettings { read_only: false, exists: !missing || !self.needs_file, values, features }
    }

    pub(in crate::games) fn keys(&self, root: &Path, version: Option<&str>) -> CameraKeys {
        let Some(Current { values, bound, missing }) = self.read(root) else {
            return CameraKeys { read_only: true, ..Default::default() };
        };
        let key = |action: CameraAction| {
            let switch = action.feature().and_then(CameraFeature::switch);
            let active = switch.is_none_or(|switch| is_on(&values, switch));
            CameraKey { key: self.key_of(action, &values, &bound), active }
        };
        let known = |action: &CameraAction| (self.has)(CameraField::Action(*action), version);
        let has_pad = (self.has)(CameraField::Pad(PadField::PadChord), version);
        CameraKeys {
            read_only: false,
            exists: !missing || !self.needs_file,
            enabled: is_on(&values, CameraField::Enabled),
            pad_toggle: is_on(&values, CameraField::PadToggle),
            actions: CameraAction::ALL.into_iter().filter(known).map(|action| (action, key(action))).collect(),
            pad: has_pad.then(|| pad_of(&values)).flatten(),
        }
    }

    /// A change in the form it is written, or nothing when the runtime of this version would refuse it.
    fn checked(&self, field: CameraField, value: &CameraValue, version: Option<&str>) -> Option<CameraValue> {
        if !(self.has)(field, version) {
            return None;
        }
        if let CameraField::Action(action) = field {
            let CameraValue::Word(key) = value else { return None };
            return (self.key)(action, key_name(key)).map(|key| key.as_str().into());
        }
        let parsed = (self.parse)(field, value)?;
        // What is left of a number once it is written must still be one the runtime takes.
        if let CameraValue::Number(_) = parsed { (self.parse)(field, &parsed.text().as_str().into()) } else { Some(parsed) }
    }

    /// Writes entries in a single replacement of the file.
    pub fn set(&self, root: &Path, changes: &[(CameraField, CameraValue)], version: Option<&str>) -> Result<()> {
        let changes: Option<Vec<_>> =
            changes.iter().map(|(field, value)| Some((*field, self.checked(*field, value, version)?))).collect();
        let changes = changes.filter(|changes| !changes.is_empty()).ok_or_else(|| self.failure("invalidValue"))?;
        let Current { mut values, mut bound, missing } = self.read(root).ok_or_else(|| self.failure("cameraProtected"))?;
        let turned_on = changes.iter().any(|(field, value)| *field == CameraField::Enabled && *value == true.into());
        if missing && self.needs_file && !turned_on {
            // Only turning the camera on makes the file; a missing one already means off.
            let off = changes.iter().all(|(field, _)| *field == CameraField::Enabled);
            return if off { Ok(()) } else { Err(self.failure("invalidValue")) };
        }
        let current = |values: &Values, bound: &Bound, field: CameraField| match field.free_action() {
            Some(action) => self.key_of(action, values, bound).as_str().into(),
            None => values.get(&field).cloned().unwrap_or_else(|| (self.default)(field)),
        };
        let changed: Vec<_> =
            changes.into_iter().filter(|(field, value)| current(&values, &bound, *field) != *value).collect();
        if changed.is_empty() {
            return Ok(());
        }
        for (field, value) in &changed {
            match field.free_action() {
                Some(action) => drop(bound.insert(action, value.text())),
                None => drop(values.insert(*field, value.clone())),
            }
        }
        if pad_of(&values).is_none() {
            return Err(self.failure("cameraKeyTaken"));
        }
        let keys = self.bindings(&values, &bound);
        let beside = (self.beside)(root);
        for (field, value) in &changed {
            // The key of a group that is off is not bound, so it takes nothing.
            if let CameraField::Action(action) = field
                && let Some(key) = keys.get(action).filter(|key| *key != "off")
                && (keys.iter().any(|(other, taken)| other != action && taken == key)
                    || beside.as_ref().is_some_and(|beside| beside.1 == *key))
            {
                return Err(self.failure("cameraKeyTaken"));
            }
            let feature = [CameraFeature::Dof, CameraFeature::Path, CameraFeature::Shot]
                .into_iter()
                .find(|feature| feature.switch() == Some(*field));
            if let Some(feature) = feature.filter(|_| *value != false.into())
                && let Some(conflict) = self.feature_conflict(feature, &values, &bound, beside.as_ref())
            {
                bail!(conflict);
            }
        }
        (self.save)(root, &changed, &|field| current(&values, &bound, field))
    }
}

pub fn camera_settings(root: &Path, version: Option<&str>) -> CameraSettings {
    EFMR.settings(root, version)
}

pub(super) fn camera_keys(root: &Path, version: Option<&str>) -> CameraKeys {
    EFMR.keys(root, version)
}

pub fn set_camera(root: &Path, changes: &[(CameraField, CameraValue)], version: Option<&str>) -> Result<()> {
    EFMR.set(root, changes, version)
}

#[cfg(test)]
mod tests;
