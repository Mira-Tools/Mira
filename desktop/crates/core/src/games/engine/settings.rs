//! What a player can set of the engine, in the files it reads beside `d3dx.ini`: the picture, movements and where the
//! dancers stand, video memory, sounds, matches and its own keys. They can be changed with and without the game. An entry a file leaves out has the engine's default, so
//! a new file holds only what was set. The camera has rules of its own (`camera`).
//!
//! The add-on for Direct3D 12 had switches for some of this before. There they stay in its own file, `wwmi_dx12.ini`,
//! under the same setting here, beside a few that it alone has, and what it does by itself is no setting at all.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    sync::{Mutex, MutexGuard, PoisonError},
};

use super::{Backend, Engine};
use crate::{
    games::{
        ini_file::{Dialect, Entry, Ini, Wins},
        mmd::{Placed, Spot},
        wuwa::tuning::IniFile,
    },
    install::mi_forks::write_atomic,
    prelude::*,
    support::js,
};

pub(super) const TEXTS: &str = "desktop.engine.file";

/// A file of settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EngineFile {
    Display,
    Stage,
    Match,
    Options,
    Video,
    Media,
    /// The add-on's for Direct3D 12.
    Addon,
}

const ADDON_SECTION: &str = "wwmi-dx12";
const STAGE_SECTION: &str = "stage";
/// The engine has a place for no more.
const MOST_DANCERS: u32 = 8;

impl EngineFile {
    pub const ALL: [Self; 7] =
        [Self::Display, Self::Stage, Self::Match, Self::Options, Self::Video, Self::Media, Self::Addon];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Display => "mira-display.ini",
            Self::Stage => "mira-stage.ini",
            Self::Match => "mira-match.ini",
            Self::Options => "mira-options.ini",
            Self::Video => "mira-video.ini",
            Self::Media => "mira-media.ini",
            Self::Addon => "wwmi_dx12.ini",
        }
    }

    /// The engine refuses the file for a line it does not know.
    const fn is_strict(self) -> bool {
        matches!(self, Self::Display | Self::Stage)
    }

    /// Windows reads it: by the first entry, and a switch as a number.
    const fn is_profile(self) -> bool {
        matches!(self, Self::Media | Self::Addon)
    }

    const fn dialect(self) -> Dialect {
        let max_bytes = match self {
            Self::Display => 4096,
            Self::Stage => 8192,
            _ => 1 << 16,
        };
        let wins = if self.is_profile() { Wins::First } else { Wins::Last };
        Dialect { wins, trailing_comments: false, max_bytes, texts: TEXTS }
    }

    fn path(self, engine: &Engine) -> Option<PathBuf> {
        if self == Self::Addon { engine.addon.clone() } else { Some(engine.root.join(self.name())) }
    }

    fn read(self, engine: &Engine) -> Result<Option<Loaded>> {
        let Some(path) = self.path(engine) else { return Ok(None) };
        if self != Self::Addon {
            return Ok(Ini::read(&path, self.dialect())?.map(|ini| Loaded { ini, encoding: IniFile::default() }));
        }
        let broken = |reason: &str| Error::msg(t!(format!("{TEXTS}.{reason}"), file = self.name()));
        let bytes = match fs::read(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            read => read.map_err(|_| broken("unreadable"))?,
        };
        let encoding = IniFile::decode(Some(&bytes)).map_err(|_| broken("notText"))?;
        Ok(Some(Loaded { ini: Ini::from_text(&encoding.text, self.dialect()), encoding }))
    }
}

/// A file with the encoding it goes back in.
struct Loaded {
    ini: Ini,
    encoding: IniFile,
}

impl Loaded {
    fn new(file: EngineFile) -> Self {
        // Windows reads paths and names outside the system's code page only from UTF-16.
        let wide = (file == EngineFile::Addon).then(|| IniFile::decode(Some(&[0xff, 0xfe])).unwrap_or_default());
        Self { ini: Ini::new(file.dialect()), encoding: wide.unwrap_or_default() }
    }

    fn write(&self, file: EngineFile, path: &Path) -> Result<()> {
        if file != EngineFile::Addon {
            return self.ini.write(path);
        }
        write_atomic(path, Some(&self.encoding.encode(&self.ini.text()))).map_err(|error| {
            warn!("{}: {error:#}", path.display());
            Error::msg(t!(format!("{TEXTS}.writeFailed"), file = file.name()))
        })
    }
}

/// What an entry takes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Switch(bool),
    Number { low: f64, high: f64, default: f64 },
    /// A number, or `off` at first.
    Limit { low: f64, high: f64 },
    /// The first is the default.
    Words(&'static [&'static str]),
    /// Nothing at first. `chord` takes modifiers as well.
    Key { chord: bool },
}

/// How the add-on for Direct3D 12 has the same setting.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Addon {
    /// 0 or 1, with what it is without the entry.
    Flag(&'static str, bool),
    /// A factor in percent, with the smallest and the largest.
    Percent(&'static str, f64, f64),
    /// The same number.
    Number(&'static str),
    /// The number each word has. The first is the default.
    Words(&'static str, &'static [(&'static str, &'static str)]),
    /// The name of one key. There is no word for none.
    Key(&'static str),
    /// It does this by itself, or not at all.
    None,
}

impl Addon {
    const fn key(self) -> Option<&'static str> {
        match self {
            Self::Flag(key, _) | Self::Percent(key, ..) | Self::Number(key) | Self::Words(key, _) | Self::Key(key) => Some(key),
            Self::None => None,
        }
    }
}

macro_rules! fields {
    ($($(#[$note:meta])* $name:ident $file:ident $section:literal $key:literal $kind:expr, $addon:expr;)*) => {
        /// An entry of a file. Those of the add-on alone have no section of the engine.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase")]
        pub enum EngineField { $($(#[$note])* $name),* }

        impl EngineField {
            pub const ALL: &'static [Self] = &[$(Self::$name),*];

            const fn entry(self) -> (EngineFile, &'static str, &'static str, Kind, Addon) {
                match self { $(Self::$name => (EngineFile::$file, $section, $key, $kind, $addon)),* }
            }
        }
    };
}

use Kind::{Key, Limit, Number, Switch, Words};

/// One key, without modifiers.
const PLAIN: Kind = Key { chord: false };
const SIZES: [(&str, &str); 5] = [("off", "0"), ("4096", "4096"), ("2048", "2048"), ("1024", "1024"), ("512", "512")];
/// The sizes, in megabytes, are what one Mod may have at most.
const PLANS: [(&str, &str); 7] =
    [("balanced", "1"), ("mods", "2"), ("original", "0"), ("1024", "3"), ("512", "4"), ("256", "5"), ("128", "6")];

fields! {
    /// Each copy of a character has its own pose, or all have the one of the main copy.
    Copies Display "skeleton" "copies" Words(&["on", "one", "off"]), Addon::None;
    /// Smaller versions of a texture are known by proof.
    Mips Display "textures" "mips" Switch(true), Addon::Flag("lod_cache", true);
    /// And by their looks.
    Look Display "textures" "look" Switch(true), Addon::Flag("lod_resemblance", true);
    HideUid Display "hide" "uid" Switch(false), Addon::Flag("hide_uid", false);
    HideOutlines Display "hide" "outlines" Switch(false), Addon::Flag("hide_char_outlines", false);
    /// The game starts without its interface.
    HideHud Display "hide" "hud" Switch(false), Addon::None;
    HudKey Display "hide" "hud_key" Key { chord: true }, Addon::Key("hud_key");
    CharacterLights Display "light" "characters" Switch(false), Addon::Flag("char_lights", false);
    LightBrightness Display "light" "brightness" Number { low: 0., high: 10., default: 1. }, Addon::Percent("char_lights_strength", 0., 300.);
    OutlineWidth Addon "" "outline_width" Number { low: 0.25, high: 3., default: 1. }, Addon::Percent("outline_width", 25., 300.);
    /// Mods without a mesh stay while the game traces rays.
    RayTracedMods Addon "" "rt_textures" Switch(false), Addon::Flag("rt_textures", false);

    /// Off while the file is missing.
    Stage Stage "stage" "enabled" Switch(true), Addon::None;
    Loop Stage "stage" "loop" Switch(false), Addon::None;
    Camera Stage "stage" "camera" Switch(true), Addon::None;
    Music Stage "stage" "music" Switch(true), Addon::None;
    Volume Stage "stage" "volume" Number { low: 0., high: 1., default: 0.6 }, Addon::None;
    /// A motion for one is danced by everybody on screen.
    Squad Stage "stage" "squad" Switch(false), Addon::None;
    StopOnMove Stage "stage" "stop_on_move" Switch(true), Addon::None;
    Cloth Stage "stage" "cloth" Words(&["live", "stable", "frozen"]), Addon::None;
    Legs Stage "stage" "legs" Switch(true), Addon::None;
    Faces Stage "stage" "faces" Switch(true), Addon::None;
    /// Seconds.
    Fade Stage "stage" "fade" Number { low: 0., high: 5., default: 0.4 }, Addon::None;
    CameraDistance Stage "stage" "camera_distance" Number { low: 0.25, high: 4., default: 1. }, Addon::None;
    CameraHeight Stage "stage" "camera_height" Number { low: -2., high: 2., default: 0. }, Addon::None;
    CameraFov Stage "stage" "camera_fov" Number { low: -60., high: 60., default: 0. }, Addon::None;
    PlayKey Stage "stage" "play" PLAIN, Addon::None;
    PauseKey Stage "stage" "pause" PLAIN, Addon::None;
    NextKey Stage "stage" "next" PLAIN, Addon::None;
    PreviousKey Stage "stage" "previous" PLAIN, Addon::None;
    LeadKey Stage "stage" "lead" PLAIN, Addon::None;
    /// Chooses what the other keys move: the stage, then one dancer after another.
    PlaceNextKey Stage "stage" "place_next" PLAIN, Addon::None;
    PlaceLeftKey Stage "stage" "place_left" PLAIN, Addon::None;
    PlaceRightKey Stage "stage" "place_right" PLAIN, Addon::None;
    PlaceForwardKey Stage "stage" "place_forward" PLAIN, Addon::None;
    PlaceBackKey Stage "stage" "place_back" PLAIN, Addon::None;
    PlaceUpKey Stage "stage" "place_up" PLAIN, Addon::None;
    PlaceDownKey Stage "stage" "place_down" PLAIN, Addon::None;
    PlaceTurnLeftKey Stage "stage" "place_turn_left" PLAIN, Addon::None;
    PlaceTurnRightKey Stage "stage" "place_turn_right" PLAIN, Addon::None;
    PlaceResetKey Stage "stage" "place_reset" PLAIN, Addon::None;
    /// Pulls the part of a dancer under the cursor along, usually a button of the mouse.
    DragKey Stage "stage" "drag" PLAIN, Addon::None;

    /// Mod textures give way while the card runs short.
    Budget Video "VideoMemory" "budget" Switch(true), Addon::None;
    /// The same, with the choices of the add-on.
    BudgetPlan Addon "" "tex_budget" Words(&["balanced"]), Addon::Words("tex_budget", &PLANS);
    /// Percent of the budget that stays free for the game.
    GameShare Video "VideoMemory" "game_share" Number { low: 10., high: 80., default: 50. }, Addon::Number("tex_game_share");
    /// Megabytes.
    CardLimit Video "VideoMemory" "card_limit" Limit { low: 512., high: 131_072. }, Addon::None;
    TextureSize Video "VideoMemory" "texture_max_size" Words(&["off", "4096", "2048", "1024"]), Addon::Words("tex_max_size", &SIZES);
    FollowDistance Addon "" "tex_distance" Switch(false), Addon::Flag("tex_distance", false);
    LoadBehind Video "VideoMemory" "background_load" Switch(false), Addon::Flag("tex_background", true);

    Sounds Media "Audio" "enabled" Switch(true), Addon::None;
    SoundVolume Media "Audio" "volume" Number { low: 0., high: 4., default: 1. }, Addon::None;
    MuteBehind Media "Audio" "mute_in_background" Switch(false), Addon::None;
    Videos Media "Video" "enabled" Switch(true), Addon::None;

    /// Sections follow a mesh to the hash an update gave it.
    Remap Match "" "remap" Switch(true), Addon::None;
    Watch Match "" "watch" Switch(true), Addon::None;

    ModsKey Options "mira" "mods_key" Key { chord: true }, Addon::None;
    /// Mods are switched from here alone.
    MenuOnly Options "mira" "menu_only" Switch(false), Addon::None;
    ControlPipe Options "mira" "control_pipe" Switch(true), Addon::None;
}

const OFF: &str = "off";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum EngineValue {
    Switch(bool),
    Number(f64),
    Word(String),
    /// In the words of 3DMigoto, `ctrl VK_F7`.
    Key(Option<String>),
}

impl From<bool> for EngineValue {
    fn from(on: bool) -> Self {
        Self::Switch(on)
    }
}

impl From<f64> for EngineValue {
    fn from(value: f64) -> Self {
        Self::Number(value)
    }
}

impl From<&str> for EngineValue {
    fn from(word: &str) -> Self {
        Self::Word(word.into())
    }
}

fn number_text(number: f64) -> String {
    js::number((number * 1000.).round() / 1000.)
}

impl EngineField {
    /// The file that has the setting with a backend. Nothing where it is none.
    pub fn file(self, backend: Backend) -> Option<EngineFile> {
        let (file, _, _, _, addon) = self.entry();
        match (backend, file) {
            (Backend::Dx12, EngineFile::Display | EngineFile::Video) => addon.key().map(|_| EngineFile::Addon),
            (Backend::Dx11, EngineFile::Addon) => None,
            _ => Some(file),
        }
    }

    /// The name in the add-on's file. Nothing for what it has no entry for.
    pub(super) const fn addon_key(self) -> Option<&'static str> {
        self.entry().4.key()
    }

    /// It is about putting dancers elsewhere, which came after the rest of the movements.
    pub(super) fn needs_places(self) -> bool {
        self == Self::DragKey || self.entry().2.starts_with("place_")
    }

    /// The name in the engine's file.
    pub const fn key(self) -> &'static str {
        self.entry().2
    }

    /// The name of its text: the one in the file, unless another entry has it as well.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Sounds => "sounds",
            Self::Videos => "videos",
            _ => self.key(),
        }
    }

    /// The words it takes with a backend.
    pub fn words(self, backend: Backend) -> Vec<&'static str> {
        match (self.file(backend), self.entry().4, self.entry().3) {
            (Some(EngineFile::Addon), Addon::Words(_, words), _) => words.iter().map(|(word, _)| *word).collect(),
            (_, _, Words(words)) => words.to_vec(),
            _ => Vec::new(),
        }
    }

    pub const fn is_key(self) -> bool {
        matches!(self.entry().3, Key { .. })
    }

    /// Whether the key can be pressed with others.
    pub(super) fn takes_modifiers(self, backend: Backend) -> bool {
        self.file(backend) != Some(EngineFile::Addon) && self.entry().3 == Key { chord: true }
    }

    pub fn default_value(self) -> EngineValue {
        match self.entry().3 {
            Switch(on) => on.into(),
            Number { default, .. } => default.into(),
            Words(words) => words[0].into(),
            Limit { .. } => OFF.into(),
            Key { .. } => EngineValue::Key(None),
        }
    }

    /// Without the file, where that is not the same as with an empty one.
    fn default_without_file(self) -> EngineValue {
        match self {
            Self::Stage | Self::Look => false.into(),
            _ => self.default_value(),
        }
    }

    /// The value the engine makes of a text, or nothing when it would refuse it.
    fn parse(self, text: &str) -> Option<EngineValue> {
        match self.entry().3 {
            Switch(_) if self.entry().0 == EngineFile::Media => Some((digits(text) != 0.).into()),
            Switch(_) => match text.to_ascii_lowercase().as_str() {
                "on" | "1" => Some(true.into()),
                "off" | "0" => Some(false.into()),
                _ => None,
            },
            Number { low, high, .. } => text.parse().ok().filter(|value| (low..=high).contains(value)).map(EngineValue::Number),
            Words(words) => words.iter().find(|word| word.eq_ignore_ascii_case(text)).map(|word| (*word).into()),
            Limit { .. } if text.eq_ignore_ascii_case(OFF) || text == "0" => Some(OFF.into()),
            // A smaller one than is offered here still counts.
            Limit { .. } => text.parse().ok().filter(|value: &f64| *value > 0.).map(EngineValue::Number),
            Key { .. } if text.eq_ignore_ascii_case(OFF) => Some(EngineValue::Key(None)),
            Key { .. } => is_key_text(text).then(|| EngineValue::Key(Some(text.to_owned()))),
        }
    }

    /// A change as it is written, or nothing when the engine would refuse it.
    fn text(self, value: &EngineValue) -> Option<String> {
        Some(match (self.entry().3, value) {
            (Switch(_), EngineValue::Switch(on)) if matches!(self.entry().0, EngineFile::Match | EngineFile::Media) => {
                u8::from(*on).to_string()
            }
            (Switch(_), EngineValue::Switch(on)) => if *on { "on" } else { OFF }.to_owned(),
            (Number { low, high, .. }, EngineValue::Number(number)) if (low..=high).contains(number) => number_text(*number),
            (Words(words), EngineValue::Word(word)) if words.contains(&word.as_str()) => word.clone(),
            (Limit { .. }, EngineValue::Word(word)) if word == OFF => word.clone(),
            (Limit { low, high }, EngineValue::Number(number)) if (low..=high).contains(number) => number_text(number.round()),
            (Key { .. }, EngineValue::Key(None)) => OFF.to_owned(),
            (Key { .. }, EngineValue::Key(Some(key))) if is_key_text(key) => key.clone(),
            _ => return None,
        })
    }

    /// The value the add-on makes of its own entry. It reads the digits a text begins with.
    fn parse_addon(self, text: &str) -> Option<EngineValue> {
        match (self.entry().4, self.entry().3) {
            (Addon::Flag(..), _) => Some((digits(text) != 0.).into()),
            (Addon::Percent(_, low, high), _) => Some((digits(text).clamp(low, high) / 100.).into()),
            (Addon::Number(_), Number { low, high, .. }) => Some(digits(text).clamp(low, high).into()),
            (Addon::Words(_, words), _) => {
                let found = words.iter().find(|(_, number)| number.parse() == Ok(digits(text)));
                Some(found.unwrap_or(&words[0]).0.into())
            }
            (Addon::Key(_), _) => Some(EngineValue::Key(Some(text.to_owned()).filter(|text| !text.is_empty()))),
            (Addon::Number(_) | Addon::None, _) => None,
        }
    }

    /// Nothing takes the entry out, which means no key for it.
    fn addon_text(self, value: &EngineValue) -> Option<Option<String>> {
        Some(Some(match (self.entry().4, value) {
            (Addon::Flag(..), EngineValue::Switch(on)) => u8::from(*on).to_string(),
            (Addon::Percent(_, low, high), EngineValue::Number(number)) if (low..=high).contains(&(number * 100.).round()) => {
                number_text((number * 100.).round())
            }
            (Addon::Number(_), EngineValue::Number(number)) => self.text(&number.round().into())?,
            (Addon::Words(_, words), EngineValue::Word(word)) => words.iter().find(|(known, _)| known == word)?.1.to_owned(),
            (Addon::Key(_), EngineValue::Key(None)) => return Some(None),
            (Addon::Key(_), EngineValue::Key(Some(key))) if is_key_text(key) && !key.contains(' ') => key.clone(),
            _ => return None,
        }))
    }

    /// What the running game is told instead of reading the files again. Nothing for what it only reads from them.
    pub(super) fn movement_option(self, value: &EngineValue) -> Option<String> {
        let (file, _, _, kind, _) = self.entry();
        (file == EngineFile::Stage && !matches!(kind, Key { .. })).then(|| self.text(value)).flatten()
    }
}

/// The number a text begins with, as Windows reads one.
fn digits(text: &str) -> f64 {
    let end = text.find(|letter: char| !letter.is_ascii_digit()).unwrap_or(text.len());
    text[..end].parse().unwrap_or_default()
}

/// Names and modifiers with blanks between them, as `[Key…]` sections have them.
fn is_key_text(text: &str) -> bool {
    !text.trim().is_empty() && text.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b' '))
}

/// A line the engine cannot use. In a strict file it makes the whole of it void.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineProblem {
    pub file: EngineFile,
    /// From 1.
    pub line: usize,
    pub text: String,
    /// The entry that is wrong, which `None` as its value puts right.
    pub field: Option<EngineField>,
}

/// Everything that can be set, as the files have it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EngineSettings {
    pub backend: Backend,
    values: BTreeMap<EngineField, EngineValue>,
    /// The files that are there.
    files: BTreeSet<EngineFile>,
    /// Files with something in them that the manager would destroy, and why.
    protected: BTreeMap<EngineFile, String>,
    /// Who was put elsewhere for every performance.
    pub places: Vec<Placed>,
    pub problems: Vec<EngineProblem>,
}

impl EngineSettings {
    /// Whether there is such a setting with this backend.
    pub fn has(&self, field: EngineField) -> bool {
        field.file(self.backend).is_some()
    }

    /// Nothing for an entry the file leaves out.
    pub fn saved(&self, field: EngineField) -> Option<&EngineValue> {
        self.values.get(&field)
    }

    pub fn get(&self, field: EngineField) -> EngineValue {
        if let Some(value) = self.saved(field) {
            return value.clone();
        }
        match (field.file(self.backend), field.entry().4) {
            (Some(EngineFile::Addon), Addon::Flag(_, on)) => on.into(),
            (Some(EngineFile::Addon), Addon::Words(_, words)) => words[0].0.into(),
            (Some(file), _) if file != EngineFile::Addon && !self.files.contains(&file) => field.default_without_file(),
            _ => field.default_value(),
        }
    }

    pub fn is_on(&self, field: EngineField) -> bool {
        self.get(field) == EngineValue::Switch(true)
    }

    pub fn number(&self, field: EngineField) -> f64 {
        match self.get(field) {
            EngineValue::Number(number) => number,
            _ => 0.,
        }
    }

    pub fn word(&self, field: EngineField) -> String {
        match self.get(field) {
            EngineValue::Word(word) => word,
            _ => String::new(),
        }
    }

    pub fn key(&self, field: EngineField) -> Option<String> {
        match self.get(field) {
            EngineValue::Key(key) => key,
            _ => None,
        }
    }

    /// Why a setting cannot be changed here.
    pub fn protected(&self, field: EngineField) -> Option<&str> {
        self.protected_file(field.file(self.backend)?)
    }

    pub fn protected_file(&self, file: EngineFile) -> Option<&str> {
        self.protected.get(&file).map(String::as_str)
    }
}

/// Lines of a strict file beside those the engine knows, and entries that are there twice.
fn strangers(file: EngineFile, ini: &Ini) -> Vec<EngineProblem> {
    let problem = |line: usize, text: String| EngineProblem { file, line: line + 1, text, field: None };
    let mut found: Vec<_> = ini.strangers().into_iter().map(|(line, text)| problem(line, text.to_owned())).collect();
    let mut seen = BTreeSet::new();
    for (section, entries) in ini.sections() {
        for entry in entries {
            let name = (section.to_ascii_lowercase(), entry.key.to_ascii_lowercase());
            let known = EngineField::ALL.iter().any(|field| {
                let (own, section, key, ..) = field.entry();
                own == file && (section, key) == (name.0.as_str(), name.1.as_str())
            });
            // These two are for those who write the file.
            let known = known || matches!((name.0.as_str(), name.1.as_str()), ("textures", "cache" | "import") | ("stage", "folder"));
            let known = known || name.0 == STAGE_SECTION && dancer_of(&name.1).is_some();
            if !known || !seen.insert(name) {
                found.push(problem(entry.line, format!("{}={}", entry.key, entry.value)));
            }
        }
    }
    found
}

pub fn read(engine: &Engine) -> EngineSettings {
    let mut settings = EngineSettings { backend: engine.backend, ..Default::default() };
    for file in EngineFile::ALL {
        let loaded = match file.read(engine) {
            Ok(Some(loaded)) => loaded,
            Ok(None) => continue,
            Err(error) => {
                settings.protected.insert(file, error.to_string());
                continue;
            }
        };
        settings.files.insert(file);
        for field in EngineField::ALL.iter().filter(|field| field.file(engine.backend) == Some(file)) {
            let (_, section, key, _, addon) = field.entry();
            let entry = match (file, addon.key()) {
                (EngineFile::Addon, Some(key)) => loaded.ini.entry(ADDON_SECTION, key),
                (EngineFile::Match, _) => anywhere(&loaded.ini, key),
                _ => loaded.ini.entry(section, key),
            };
            let Some(entry) = entry else {
                // Before the plans had a name for the sizes, they were counted without the second.
                let old = (*field == EngineField::BudgetPlan).then(|| loaded.ini.entry(ADDON_SECTION, "tex_mod_budget")).flatten();
                if let Some(old) = old.map(|old| digits(old.value)) {
                    let plan = if old >= 2. { old + 1. } else { old };
                    settings.values.extend(field.parse_addon(&number_text(plan)).map(|value| (*field, value)));
                }
                continue;
            };
            let value = if file == EngineFile::Addon { field.parse_addon(entry.value) } else { field.parse(entry.value) };
            match value {
                Some(value) => drop(settings.values.insert(*field, value)),
                None => settings.problems.push(EngineProblem {
                    file,
                    line: entry.line + 1,
                    text: format!("{}={}", entry.key, entry.value),
                    field: Some(*field),
                }),
            }
        }
        if file == EngineFile::Stage {
            for entry in loaded.ini.section(STAGE_SECTION) {
                let Some(dancer) = dancer_of(&entry.key.to_ascii_lowercase()) else { continue };
                match spot_of(entry.value) {
                    Some(spot) if spot != Spot::default() => settings.places.push(Placed { dancer, spot }),
                    Some(_) => {}
                    None => settings.problems.push(EngineProblem {
                        file,
                        line: entry.line + 1,
                        text: format!("{}={}", entry.key, entry.value),
                        field: None,
                    }),
                }
            }
            settings.places.sort_by_key(|placed| placed.dancer);
        }
        if file.is_strict() && !(file == EngineFile::Display && engine.backend == Backend::Dx12) {
            settings.problems.extend(strangers(file, &loaded.ini));
        }
    }
    settings.problems.sort_by_key(|problem| (problem.file, problem.line));
    settings
}

/// Whose place an entry has: `place` is that of the stage, 0, and `place1` that of the dancer who leads.
fn dancer_of(key: &str) -> Option<u32> {
    match key.strip_prefix("place")? {
        "" => Some(0),
        number if number.len() == 1 => number.parse().ok().filter(|number| (1..=MOST_DANCERS).contains(number)),
        _ => None,
    }
}

/// Right, up, forward and the turn. Nothing for what the engine refuses.
fn spot_of(text: &str) -> Option<Spot> {
    let numbers: Option<Vec<f64>> = text.split(',').map(|number| number.trim().parse().ok()).collect();
    let [x, y, z, turn] = numbers?[..] else { return None };
    let is_near = x.abs() <= Spot::REACH && y.abs() <= Spot::HEIGHT && z.abs() <= Spot::REACH && turn.abs() <= 360.;
    is_near.then_some(Spot { x, y, z, turn })
}

/// Writes where dancers, and the stage as 0, stand. Nothing takes one back to where a performance has it.
pub(super) fn write_places(engine: &Engine, places: &[(u32, Option<Spot>)]) -> Result<()> {
    let _writing = writing();
    let file = EngineFile::Stage;
    let loaded = file.read(engine)?;
    if loaded.is_none() && places.iter().all(|(_, spot)| spot.is_none()) {
        return Ok(());
    }
    let mut loaded = loaded.unwrap_or_else(|| {
        let mut new = Loaded::new(file);
        // The file alone would turn the movements on.
        new.ini.set(STAGE_SECTION, EngineField::Stage.key(), OFF);
        new
    });
    for (dancer, spot) in places {
        ensure!(*dancer <= MOST_DANCERS, t!("desktop.engine.file.invalidValue"));
        let key = if *dancer == 0 { "place".to_owned() } else { format!("place{dancer}") };
        match spot.map(Spot::within).filter(|spot| *spot != [0.; 4]) {
            Some([x, y, z, turn]) => loaded.ini.set(STAGE_SECTION, &key, &format!("{x:.3},{y:.3},{z:.3},{turn:.1}")),
            None => loaded.ini.remove(STAGE_SECTION, &key),
        }
    }
    let path = file.path(engine).ok_or_else(|| Error::msg(t!("desktop.engine.notes.gameMissing")))?;
    loaded.write(file, &path)
}

/// The engine reads the two entries of its matches wherever they stand.
fn anywhere<'a>(ini: &'a Ini, key: &str) -> Option<Entry<'a>> {
    ini.entries().into_iter().rfind(|entry| entry.key == key)
}

/// Held while a file is read, changed and written.
static WRITING: Mutex<()> = Mutex::new(());

pub(super) fn writing() -> MutexGuard<'static, ()> {
    WRITING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Writes entries. `None` goes back to the engine's own.
pub(super) fn write(engine: &Engine, changes: &[(EngineField, Option<EngineValue>)]) -> Result<()> {
    let _writing = writing();
    let refused = || Error::msg(t!("desktop.engine.file.invalidValue"));
    let mut files: BTreeMap<EngineFile, (Loaded, bool)> = BTreeMap::new();
    for (field, value) in changes {
        let file = field.file(engine.backend).ok_or_else(refused)?;
        if let std::collections::btree_map::Entry::Vacant(place) = files.entry(file) {
            let loaded = file.read(engine)?;
            let is_new = loaded.is_none();
            place.insert((loaded.unwrap_or_else(|| Loaded::new(file)), is_new));
        }
        let Some((loaded, _)) = files.get_mut(&file) else { continue };
        let (_, section, key, _, addon) = field.entry();
        let (section, key, text) = match (file, addon.key(), value) {
            (EngineFile::Addon, Some(key), Some(value)) => (ADDON_SECTION, key, field.addon_text(value).ok_or_else(refused)?),
            (EngineFile::Addon, Some(key), None) => (ADDON_SECTION, key, None),
            (_, _, Some(value)) => (section, key, Some(field.text(value).ok_or_else(refused)?)),
            (_, _, None) => (section, key, None),
        };
        match (file, text) {
            (EngineFile::Match, text) => loaded.ini.set_anywhere(key, text.as_deref()),
            (_, Some(text)) => loaded.ini.set(section, key, &text),
            (_, None) => loaded.ini.remove(section, key),
        }
    }
    // With the file alone the engine would also begin to compare pictures.
    let has_look = changes.iter().any(|(field, _)| *field == EngineField::Look);
    if let Some((display, true)) = files.get_mut(&EngineFile::Display).filter(|_| !has_look) {
        display.ini.set("textures", "look", OFF);
    }
    for (file, (loaded, _)) in files {
        let path = file.path(engine).ok_or_else(|| Error::msg(t!("desktop.engine.notes.gameMissing")))?;
        loaded.write(file, &path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{super::tests::engine, EngineField::*, *};

    #[test]
    fn a_file_holds_what_was_set_and_keeps_the_rest() {
        let folder = tempfile::tempdir().unwrap();
        let engine = engine(folder.path());
        let text = |file: EngineFile| fs::read_to_string(folder.path().join(file.name())).unwrap();
        let first = read(&engine);
        assert!(!first.is_on(Stage) && !first.is_on(Look) && first.is_on(Mips) && first.is_on(Remap));
        let changes = [
            (HideUid, Some(true.into())),
            (HudKey, Some(EngineValue::Key(Some("ctrl VK_F7".into())))),
            (LightBrightness, Some(1.55.into())),
            (Stage, Some(true.into())),
            (Cloth, Some("frozen".into())),
            (Remap, Some(false.into())),
            (ModsKey, Some(EngineValue::Key(Some("VK_F11".into())))),
        ];
        write(&engine, &changes).unwrap();
        // The file alone would turn the comparison of pictures on.
        let display = "[hide]\r\nuid=on\r\nhud_key=ctrl VK_F7\r\n\r\n[light]\r\nbrightness=1.55\r\n\r\n[textures]\r\nlook=off\r\n";
        assert_eq!(text(EngineFile::Display), display);
        assert_eq!(text(EngineFile::Stage), "[stage]\r\nenabled=on\r\ncloth=frozen\r\n");
        assert_eq!(text(EngineFile::Match), "remap=0\r\n");
        assert_eq!(text(EngineFile::Options), "[mira]\r\nmods_key=VK_F11\r\n");
        let saved = read(&engine);
        assert_eq!((saved.key(HudKey).as_deref(), saved.number(LightBrightness)), (Some("ctrl VK_F7"), 1.55));
        assert!(saved.problems.is_empty() && !saved.is_on(Remap) && saved.word(Cloth) == "frozen");

        let own = "; mine\n[Hide]\nUID = 1\n# end\n[textures]\ncache = D:\\Looks ; kept\n";
        fs::write(folder.path().join("mira-display.ini"), own).unwrap();
        fs::write(folder.path().join("mira-match.ini"), "; mine\n[match]\nwatch = 1\nremap = 1\n").unwrap();
        write(&engine, &[(HideUid, Some(false.into())), (Remap, Some(false.into())), (Watch, None)]).unwrap();
        assert_eq!(text(EngineFile::Display), own.replace("UID = 1", "UID = off"));
        assert_eq!(text(EngineFile::Match), "; mine\n[match]\nremap = 0\n");
        assert!(read(&engine).problems.is_empty() && read(&engine).is_on(Look));
    }

    #[test]
    fn places_stand_beside_the_settings_of_movements() {
        let folder = tempfile::tempdir().unwrap();
        let engine = engine(folder.path());
        let text = || fs::read_to_string(folder.path().join("mira-stage.ini")).unwrap();
        write_places(&engine, &[(0, None)]).unwrap();
        assert!(!folder.path().join("mira-stage.ini").exists());
        let moved = Spot { x: -0.4, y: 3., z: 1.23456, turn: 180. };
        write_places(&engine, &[(2, Some(moved)), (0, Some(Spot { z: 1.5, ..Default::default() }))]).unwrap();
        // The file alone would turn the movements on, and nobody goes further than the engine lets them.
        assert_eq!(text(), "[stage]\r\nenabled=off\r\nplace2=-0.400,2.000,1.235,180.0\r\nplace=0.000,0.000,1.500,0.0\r\n");
        let saved = read(&engine);
        assert_eq!(saved.places.iter().map(|placed| placed.dancer).collect::<Vec<_>>(), [0, 2]);
        assert!(saved.problems.is_empty() && saved.places[1].spot == Spot { y: 2., z: 1.235, ..moved });
        write_places(&engine, &[(2, None), (0, Some(Spot::default()))]).unwrap();
        assert_eq!(text(), "[stage]\r\nenabled=off\r\n");
        assert!(write_places(&engine, &[(9, Some(moved))]).is_err());
        fs::write(folder.path().join("mira-stage.ini"), "[stage]\nplace=0,0,9,0\nplace9=0,0,0,0\nplace3=0,0,0,0\nplace_next=F8\n").unwrap();
        let found: Vec<_> = read(&engine).problems.into_iter().map(|problem| problem.line).collect();
        assert_eq!(found, [2, 3]);
    }

    #[test]
    fn memory_and_media_are_written_as_their_readers_take_them() {
        let folder = tempfile::tempdir().unwrap();
        let engine = engine(folder.path());
        let text = |file: EngineFile| fs::read_to_string(folder.path().join(file.name())).unwrap();
        let changes = [
            (GameShare, Some(30.0.into())),
            (CardLimit, Some(8192.0.into())),
            (TextureSize, Some("2048".into())),
            (LoadBehind, Some(true.into())),
            (Videos, Some(false.into())),
            (SoundVolume, Some(0.5.into())),
        ];
        write(&engine, &changes).unwrap();
        let video = "[VideoMemory]\r\ngame_share=30\r\ncard_limit=8192\r\ntexture_max_size=2048\r\nbackground_load=on\r\n";
        assert_eq!(text(EngineFile::Video), video);
        // Windows reads these, and takes `on` for 0.
        assert_eq!(text(EngineFile::Media), "[Video]\r\nenabled=0\r\n\r\n[Audio]\r\nvolume=0.5\r\n");
        let saved = read(&engine);
        assert_eq!((saved.get(CardLimit), saved.is_on(Sounds), saved.is_on(Videos)), (8192.0.into(), true, false));
        write(&engine, &[(CardLimit, Some("off".into()))]).unwrap();
        assert_eq!(read(&engine).get(CardLimit), "off".into());
        assert!(!saved.has(BudgetPlan) && write(&engine, &[(TextureSize, Some("512".into()))]).is_err());

        let engine = Engine { backend: Backend::Dx12, ..engine };
        fs::write(folder.path().join("wwmi_dx12.ini"), "[wwmi-dx12]\ntex_mod_budget=2\noutline_width=125\ntex_max_size=512\n").unwrap();
        let settings = read(&engine);
        // The older name of the plan counted without the second.
        assert_eq!((settings.word(BudgetPlan).as_str(), settings.word(TextureSize).as_str()), ("1024", "512"));
        assert!(settings.number(OutlineWidth) == 1.25 && settings.is_on(LoadBehind) && !settings.has(Budget));
        write(&engine, &[(BudgetPlan, Some("mods".into())), (RayTracedMods, Some(true.into()))]).unwrap();
        assert!(text(EngineFile::Addon).ends_with("tex_max_size=512\ntex_budget=2\nrt_textures=1\n"));
        assert_eq!(read(&engine).word(BudgetPlan), "mods");
    }

    #[test]
    fn nothing_the_engine_refuses_is_written_and_what_it_refuses_is_told() {
        let folder = tempfile::tempdir().unwrap();
        let engine = engine(folder.path());
        let refused: [(EngineField, EngineValue); 7] = [
            (LightBrightness, 11.0.into()),
            (Volume, f64::NAN.into()),
            (Cloth, "soft".into()),
            (HideUid, "on".into()),
            (ModsKey, EngineValue::Key(Some("ctrl; x".into()))),
            (ModsKey, EngineValue::Key(Some(" ".into()))),
            (CameraFov, 61.0.into()),
        ];
        for (field, value) in refused {
            assert!(write(&engine, &[(field, Some(value.clone()))]).is_err(), "{field:?} {value:?}");
        }
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
        // A comment behind a value is part of it, so the engine drops the file.
        let text = "volume=1\n[stage]\nloop=on ; always\nglow=2\nsquad=on\nsquad=off\n";
        fs::write(folder.path().join("mira-stage.ini"), text).unwrap();
        let found: Vec<_> = read(&engine).problems.into_iter().map(|problem| (problem.line, problem.field)).collect();
        assert_eq!(found, [(1, None), (3, Some(Loop)), (4, None), (6, None)]);
        fs::write(folder.path().join("mira-stage.ini"), "x\n".repeat(5000)).unwrap();
        assert!(read(&engine).protected(Volume).is_some() && write(&engine, &[(Volume, None)]).is_err());
    }

    #[test]
    fn on_direct3d_12_the_same_switches_are_those_of_the_add_on() {
        let folder = tempfile::tempdir().unwrap();
        let engine = Engine { backend: Backend::Dx12, ..engine(folder.path()) };
        let file = folder.path().join("wwmi_dx12.ini");
        let own = "[wwmi-dx12]\r\nwwmi_dir = D:\\数据\\WWMI\r\nhide_uid=0\r\nchar_lights_strength=250\r\n";
        let wide: Vec<u8> = format!("\u{feff}{own}").encode_utf16().flat_map(u16::to_le_bytes).collect();
        fs::write(&file, wide).unwrap();
        let settings = read(&engine);
        assert!(settings.has(HideUid) && !settings.has(Copies) && !settings.has(HideHud) && settings.has(Volume));
        assert_eq!((settings.number(LightBrightness), settings.is_on(Look), settings.is_on(HideUid)), (2.5, true, false));
        let changes = [
            (HideUid, Some(true.into())),
            (LightBrightness, Some(1.2.into())),
            (HudKey, Some(EngineValue::Key(Some("VK_F8".into())))),
        ];
        write(&engine, &changes).unwrap();
        let text = || IniFile::decode(Some(&fs::read(&file).unwrap())).unwrap().text;
        let expected = own.replace("hide_uid=0", "hide_uid=1").replace("250", "120");
        assert_eq!(text(), format!("{expected}hud_key=VK_F8\r\n"));
        write(&engine, &[(HudKey, Some(EngineValue::Key(None)))]).unwrap();
        assert_eq!(text(), expected);
        assert!(write(&engine, &[(HudKey, Some(EngineValue::Key(Some("ctrl VK_F8".into()))))]).is_err());
        assert!(write(&engine, &[(Copies, Some("one".into()))]).is_err() && !folder.path().join("mira-display.ini").exists());
    }
}
