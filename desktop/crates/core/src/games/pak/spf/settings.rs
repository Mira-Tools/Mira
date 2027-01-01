//! What a player can set of SPF, in the files it reads from its data folder: `spf.ini`, and one for each feature.
//! They can be changed with and without the game. An entry a file leaves out has SPF's default, so a new file holds
//! only what was set. The camera has rules of its own (`camera`).

use std::{collections::BTreeMap, sync::Mutex};

use super::{
    dialect,
    key::{SpfKey, key_text},
    pipe,
};
use crate::{
    games::ini_file::{self as ini, Dialect, Ini, Wins},
    prelude::*,
    support::js,
};

/// A file of SPF's settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SpfFile {
    Main,
    View,
    Motion,
    Media,
    Inspect,
    World,
    Voice,
    Squad,
    Stage,
}

impl SpfFile {
    pub const ALL: [Self; 9] = [
        Self::Main,
        Self::View,
        Self::Motion,
        Self::Media,
        Self::Inspect,
        Self::World,
        Self::Voice,
        Self::Squad,
        Self::Stage,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Main => "spf.ini",
            Self::View => "view.ini",
            Self::Motion => "motion.ini",
            Self::Media => "media.ini",
            Self::Inspect => "inspect.ini",
            Self::World => "world.ini",
            Self::Voice => "voice.ini",
            Self::Squad => "squad.ini",
            Self::Stage => "stage.ini",
        }
    }

    /// The command of an SPF that reads the file, for those that came after the other features (`LOOKS_SINCE`).
    pub const fn looks(self) -> Option<&'static str> {
        match self {
            Self::World => Some("world"),
            Self::Voice => Some("voice"),
            Self::Squad => Some("squad"),
            Self::Stage => Some("stage"),
            _ => None,
        }
    }

    /// SPF reads its own file by the first entry of a name and those of its features by the last.
    pub(super) const fn dialect(self) -> Dialect {
        dialect(match self {
            Self::Main => Wins::First,
            _ => Wins::Last,
        })
    }

    pub(super) fn read(self, root: &Path) -> Result<Option<Ini>> {
        Ini::read(&root.join(self.name()), self.dialect())
    }
}

/// What an entry takes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Switch(bool),
    Number { low: f64, high: f64, default: f64 },
    /// One of a few words, or a number of the player's own. The first word is the default.
    OrNumber { words: &'static [&'static str], low: f64, high: f64 },
    /// The first is the default.
    Words(&'static [&'static str]),
    Text(&'static str),
    Key(&'static str),
    /// Six digits for red, green and blue.
    Color(&'static str),
}

const GAME: &str = "game";

/// `game`, or a number.
const fn or_game(low: f64, high: f64) -> Kind {
    OrNumber { words: &[GAME], low, high }
}

macro_rules! fields {
    ($($(#[$note:meta])* $name:ident $file:ident $section:literal $key:literal $kind:expr;)*) => {
        /// An entry of a file.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase")]
        pub enum SpfField { $($(#[$note])* $name),* }

        impl SpfField {
            pub const ALL: &'static [Self] = &[$(Self::$name),*];

            const fn entry(self) -> (SpfFile, &'static str, &'static str, Kind) {
                match self { $(Self::$name => (SpfFile::$file, $section, $key, $kind)),* }
            }
        }
    };
}

use Kind::{Color, Key, Number, OrNumber, Switch, Text, Words};

const PICTURE: Kind = Words(&[GAME, "off"]);

fields! {
    PanelKey Main "Hotkeys" "toggle_panel" Key("Insert");
    /// The panel in a window of its own, whatever draws it otherwise.
    AsiPanelKey Main "Hotkeys" "force_asi_panel" Key("Ctrl+Insert");
    ReloadKey Main "Hotkeys" "reload_controls" Key("F10");
    PauseKey Main "Hotkeys" "toggle_global_pause" Key("F11");
    /// `all_active` has every character on the screen answer, `world_first` the player's own.
    KeyPolicy Main "Hotkeys" "hotkey_conflict_policy" Words(&["all_active", "world_first"]);
    /// Mods are switched in the panel alone.
    MenuOnly Main "Hotkeys" "menu_only" Switch(false);
    Language Main "UI" "language" Text("auto");
    PanelScale Main "UI" "ui_scale" Number { low: 0.5, high: 2.5, default: 1. };
    PanelOpacity Main "UI" "background_opacity" Number { low: 0.25, high: 1., default: 0.88 };
    /// Outfits also change on the characters in the game's menus.
    SyncPreview Main "UI" "sync_ui_preview_with_world" Switch(true);
    /// Rules for materials reach only characters that have a Mod of SPF's.
    MaterialModsOnly Main "Runtime" "material_mods_only" Switch(true);
    KeepClose Main "Runtime" "disable_camera_fade" Switch(true);
    HideUid Main "Runtime" "hide_uid" Switch(true);
    /// These two follow `HideUid` until they are set.
    HideUidProfile Main "Runtime" "hide_uid_profile" Switch(true);
    HideUidPhoto Main "Runtime" "hide_uid_photo" Switch(true);
    HideName Main "Runtime" "hide_name" Switch(false);
    AutoReload Main "Runtime" "auto_hot_reload" Switch(true);
    LogLevel Main "Runtime" "log_level" Words(&["info", "error", "warn", "debug", "off"]);

    HudKey View "hud" "hide_key" Key("none");
    KeepDialogue View "hud" "keep_dialogue" Switch(true);
    HideDamage View "hud" "hide_damage" Switch(false);
    Lod0 View "picture" "lod0" Words(&["off", "characters"]);
    NearClip View "picture" "near_clip" Switch(false);
    MotionBlur View "picture" "motion_blur" PICTURE;
    Aberration View "picture" "chromatic_aberration" PICTURE;
    Vignette View "picture" "vignette" PICTURE;
    Grain View "picture" "film_grain" PICTURE;
    Bloom View "picture" "bloom" PICTURE;
    Sharpen View "picture" "sharpen" or_game(0., 3.);
    ViewDistance View "picture" "view_distance" or_game(0.5, 4.);
    FpsLimit View "picture" "fps_limit" or_game(30., 360.);

    Motion Motion "motion" "enabled" Switch(false);
    /// Empty for the folder beside SPF's.
    MotionFolder Motion "motion" "folder" Text("");
    MotionVolume Motion "motion" "volume" Number { low: 0., high: 1., default: 0.8 };
    MotionMusic Motion "motion" "music" Switch(true);
    MotionCamera Motion "motion" "camera" Switch(true);
    MotionLoop Motion "motion" "loop" Switch(false);
    /// How much later the movement runs than the music.
    MotionOffset Motion "motion" "offset_ms" Number { low: -60000., high: 60000., default: 0. };
    /// How many of the team dance a motion for one.
    MotionDancers Motion "motion" "dancers" Number { low: 1., high: 4., default: 1. };
    /// Metres between them, where the work does not say.
    MotionSpacing Motion "motion" "spacing" Number { low: 0., high: 10., default: 1.2 };
    /// How far they walk, 0 for on the spot.
    MotionScale Motion "motion" "scale" Number { low: 0., high: 5., default: 1. };
    MotionCameraDistance Motion "motion" "camera_distance" Number { low: 0.1, high: 10., default: 1. };
    /// Metres on top of the work's own.
    MotionCameraHeight Motion "motion" "camera_height" Number { low: -5., high: 5., default: 0. };
    /// Degrees on top.
    MotionCameraFov Motion "motion" "camera_fov" Number { low: -60., high: 60., default: 0. };
    /// Whether the face moves by its morphs or its bones.
    MotionExpressions Motion "motion" "expressions" Words(&["auto", "morphs", "bones", "off"]);
    /// Hair and skirts swing.
    MotionCloth Motion "motion" "cloth" Switch(true);
    /// Seconds into the show and out of it.
    MotionFade Motion "motion" "fade" Number { low: 0., high: 5., default: 0.3 };
    /// Moving the character ends the show.
    MotionStopOnMove Motion "motion" "stop_on_move" Switch(true);
    MotionStopInFight Motion "motion" "stop_in_fight" Switch(true);
    MotionPlayKey Motion "motion" "play_key" Key("none");
    MotionStopKey Motion "motion" "stop_key" Key("none");
    MotionNextKey Motion "motion" "next_key" Key("none");
    MotionPreviousKey Motion "motion" "previous_key" Key("none");
    /// Who dances beside the player. With the guests alone one of them leads.
    MotionCast Motion "motion" "cast" Words(&["both", "team", "guests"]);

    Audio Media "media" "audio" Switch(true);
    AudioVolume Media "media" "volume" Number { low: 0., high: 2., default: 0.8 };
    MuteUnfocused Media "media" "mute_unfocused" Switch(true);
    Textures Media "media" "textures" Switch(true);
    /// The longest side of a loose picture, 0 for as it is.
    TextureSize Media "media" "texture_max_size" Number { low: 0., high: 16384., default: 0. };
    Meshes Media "media" "meshes" Switch(true);
    Sequences Media "media" "sequences" Switch(true);

    PerfOverlay Inspect "perf" "overlay" Switch(false);
    PerfCorner Inspect "perf" "corner" Words(&["top_right", "top_left", "bottom_left", "bottom_right"]);
    Inspector Inspect "inspect" "enabled" Switch(false);

    World World "world" "enabled" Switch(false);
    WorldTime World "world" "time" Words(&[GAME, "dawn", "noon", "dusk", "evening", "night", "midnight"]);
    WorldWeather World "world" "weather" Words(&[GAME, "sunny", "rainy", "after_rain", "foggy"]);
    WorldNextTime World "world" "next_time" Key("none");
    WorldNextWeather World "world" "next_weather" Key("none");
    WorldKey World "world" "toggle" Key("none");

    Voice Voice "voice" "enabled" Switch(false);
    /// As the game calls it.
    VoiceLanguage Voice "voice" "language" Text(GAME);
    VoiceNext Voice "voice" "next_language" Key("none");
    VoiceKey Voice "voice" "toggle" Key("none");

    Squad Squad "squad" "enabled" Switch(false);
    Outline Squad "squad" "outline" Switch(false);
    OutlineColor Squad "squad" "outline_color" Color("ffffff");
    OutlineWidth Squad "squad" "outline_width" Number { low: 0.5, high: 4., default: 1. };
    Wet Squad "squad" "wet" OrNumber { words: &[GAME, "dry"], low: 0., high: 1. };
    Light Squad "squad" "light" Switch(false);
    LightColor Squad "squad" "light_color" Color("ffffff");
    LightStrength Squad "squad" "light_strength" Number { low: 0., high: 4., default: 1. };
    /// Of the squad's own effects, 1 for as they are.
    Effects Squad "squad" "effects" Number { low: 0., high: 1., default: 1. };
    RadialBlur Squad "squad" "radial_blur" PICTURE;
    SquadKey Squad "squad" "toggle" Key("none");

    Stage Stage "stage" "enabled" Switch(false);
    /// Guests at the same time.
    StageMost Stage "stage" "most" Number { low: 1., high: 8., default: 4. };
    /// Guests leave before the game's own photo mode.
    StageFollowPhoto Stage "stage" "follow_photo" Switch(true);
    /// Outfits are shown on this PC.
    Skins Stage "skins" "enabled" Switch(false);
}

/// What switches a part of the looks on. All of them change the running game, which the player is told of once.
pub const LOOKS: [SpfField; 5] = [SpfField::World, SpfField::Voice, SpfField::Squad, SpfField::Stage, SpfField::Skins];

/// Which outfit a character shows, both by the numbers of the game: a section of the stage with an entry for each.
const WEAR: &str = "wear";

/// The outfit for a character, by the key in the file. `None` takes the entry out.
pub type WearChange = (String, Option<i64>);

/// A number the game gives a character or an outfit.
fn game_number(text: &str) -> Option<i64> {
    text.parse().ok().filter(|number| *number > 0)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SpfValue {
    Switch(bool),
    Number(f64),
    Key(Option<SpfKey>),
    Word(String),
}

impl From<bool> for SpfValue {
    fn from(on: bool) -> Self {
        Self::Switch(on)
    }
}

impl From<f64> for SpfValue {
    fn from(value: f64) -> Self {
        Self::Number(value)
    }
}

impl From<&str> for SpfValue {
    fn from(word: &str) -> Self {
        Self::Word(word.into())
    }
}

impl From<Option<SpfKey>> for SpfValue {
    fn from(key: Option<SpfKey>) -> Self {
        Self::Key(key)
    }
}

impl SpfField {
    pub const fn file(self) -> SpfFile {
        self.entry().0
    }

    /// The name in the file.
    pub const fn key(self) -> &'static str {
        self.entry().2
    }

    /// A name no other entry on the same page has, which is also the one of its text.
    pub const fn name(self) -> &'static str {
        match self {
            Self::World => "world",
            Self::WorldKey => "world_toggle",
            Self::Voice => "voice",
            Self::VoiceKey => "voice_toggle",
            Self::Squad => "squad",
            Self::SquadKey => "squad_toggle",
            Self::Stage => "stage",
            Self::Skins => "skins",
            field => field.key(),
        }
    }

    pub fn default_value(self) -> SpfValue {
        match self.entry().3 {
            Switch(on) => on.into(),
            Number { default, .. } => default.into(),
            OrNumber { words, .. } | Words(words) => words[0].into(),
            Text(text) | Color(text) => text.into(),
            Key(key) => SpfKey::parse(key).into(),
        }
    }

    pub const fn is_key(self) -> bool {
        matches!(self.entry().3, Key(_))
    }

    /// Its features take no buttons of a controller.
    fn takes(self, key: Option<&SpfKey>) -> bool {
        self.file() == SpfFile::Main || !key.is_some_and(SpfKey::is_pad)
    }

    /// The value SPF makes of a text, or nothing when it would refuse it.
    fn parse(self, text: &str) -> Option<SpfValue> {
        let number = |low: f64, high: f64| text.parse::<f64>().ok().filter(|value| (low..=high).contains(value));
        let word = |words: &[&str]| words.iter().find(|word| word.eq_ignore_ascii_case(text)).map(|word| (*word).into());
        match self.entry().3 {
            Switch(_) => ini::switch(text).map(SpfValue::Switch),
            // SPF brings the numbers of its own file into range.
            Number { low, high, .. } if self.file() == SpfFile::Main => {
                text.parse::<f64>().ok().filter(|value| value.is_finite()).map(|value| value.clamp(low, high).into())
            }
            Number { low, high, .. } => number(low, high).map(SpfValue::Number),
            OrNumber { words, low, high } => word(words).or_else(|| number(low, high).map(SpfValue::Number)),
            Words(words) => word(words),
            Text(_) => Some(text.into()),
            Color(_) => is_color(text).then(|| text.to_ascii_lowercase().as_str().into()),
            Key(_) => Some(SpfKey::parse(text)).filter(|key| self.takes(key.as_ref())).map(Into::into),
        }
    }

    /// A change as it is written, or nothing when SPF would refuse it.
    fn text(self, value: &SpfValue) -> Option<String> {
        let is_main = self.file() == SpfFile::Main;
        let written = match value {
            SpfValue::Switch(on) => match (is_main, on) {
                (true, on) => on.to_string(),
                (false, true) => "on".into(),
                (false, false) => "off".into(),
            },
            SpfValue::Number(number) => js::number((number * 1000.).round() / 1000.),
            SpfValue::Word(word) => word.trim().to_owned(),
            SpfValue::Key(key) => key_text(key.as_ref()),
        };
        let fits = match (self.entry().3, value) {
            (Switch(_), SpfValue::Switch(_)) => true,
            (Key(_), SpfValue::Key(key)) => self.takes(key.as_ref()),
            (Number { low, high, .. } | OrNumber { low, high, .. }, SpfValue::Number(number)) => (low..=high).contains(number),
            (OrNumber { words, .. } | Words(words), SpfValue::Word(word)) => words.contains(&word.as_str()),
            (Text(_), SpfValue::Word(word)) => !word.contains(['\r', '\n', ';', '"']),
            (Color(_), SpfValue::Word(word)) => is_color(word),
            _ => false,
        };
        // The panel could not be opened again without its key.
        let is_left_open = !(self == Self::PanelKey && *value == SpfValue::Key(None));
        (fits && is_left_open).then_some(written)
    }
}

fn is_color(text: &str) -> bool {
    text.len() == 6 && text.bytes().all(|digit| digit.is_ascii_hexdigit())
}

/// An entry SPF cannot use. It keeps what it had, or takes its default at the next start.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpfProblem {
    pub file: String,
    /// From 1. Nothing for SPF's own message about a whole file.
    pub line: Option<usize>,
    pub text: String,
    /// The entry that is wrong, which `None` as its value puts right.
    pub field: Option<SpfField>,
    /// The same for the outfit of a character.
    pub wear: Option<String>,
}

/// Everything that can be set, as the files have it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SpfSettings {
    values: BTreeMap<SpfField, SpfValue>,
    /// The outfits characters show instead of their own.
    pub wear: BTreeMap<i64, i64>,
    /// Files with something in them that the manager would destroy, and why.
    protected: BTreeMap<SpfFile, String>,
    pub problems: Vec<SpfProblem>,
}

impl SpfSettings {
    /// Nothing for an entry the file leaves out.
    pub fn saved(&self, field: SpfField) -> Option<&SpfValue> {
        self.values.get(&field)
    }

    pub fn get(&self, field: SpfField) -> SpfValue {
        let follows = matches!(field, SpfField::HideUidProfile | SpfField::HideUidPhoto);
        let own = self.saved(field).cloned();
        own.unwrap_or_else(|| if follows { self.get(SpfField::HideUid) } else { field.default_value() })
    }

    pub fn is_on(&self, field: SpfField) -> bool {
        self.get(field) == SpfValue::Switch(true)
    }

    /// Nothing while the game decides.
    pub fn number(&self, field: SpfField) -> Option<f64> {
        match self.get(field) {
            SpfValue::Number(number) => Some(number),
            _ => None,
        }
    }

    pub fn word(&self, field: SpfField) -> String {
        match self.get(field) {
            SpfValue::Word(word) => word,
            _ => String::new(),
        }
    }

    pub fn key(&self, field: SpfField) -> Option<SpfKey> {
        match self.get(field) {
            SpfValue::Key(key) => key,
            _ => None,
        }
    }

    /// Why a file cannot be changed here.
    pub fn protected(&self, file: SpfFile) -> Option<&str> {
        self.protected.get(&file).map(String::as_str)
    }
}

pub fn read(root: &Path) -> SpfSettings {
    let mut settings = SpfSettings::default();
    let mut files = BTreeMap::new();
    for file in SpfFile::ALL {
        match file.read(root) {
            Ok(Some(ini)) => drop(files.insert(file, ini)),
            Ok(None) => {}
            Err(error) => drop(settings.protected.insert(file, error.to_string())),
        }
    }
    for field in SpfField::ALL {
        let (file, section, key, _) = field.entry();
        let Some(entry) = files.get(&file).and_then(|ini| ini.entry(section, key)) else { continue };
        match field.parse(entry.value) {
            Some(value) => drop(settings.values.insert(*field, value)),
            None => settings.problems.push(SpfProblem {
                file: file.name().into(),
                line: Some(entry.line + 1),
                text: format!("{key}={}", entry.value),
                field: Some(*field),
                wear: None,
            }),
        }
    }
    for entry in files.get(&SpfFile::Stage).map(|ini| ini.section(WEAR)).unwrap_or_default() {
        if let Some((pawn, skin)) = game_number(entry.key).zip(game_number(entry.value)) {
            settings.wear.insert(pawn, skin);
            continue;
        }
        settings.problems.push(SpfProblem {
            file: SpfFile::Stage.name().into(),
            line: Some(entry.line + 1),
            text: format!("{}={}", entry.key, entry.value),
            field: None,
            wear: Some(entry.key.to_owned()),
        });
    }
    settings
}

/// Whether a change is in the running game.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Applied {
    /// The game runs with SPF.
    pub running: bool,
    /// SPF has read the files again.
    pub applied: bool,
    /// What SPF says about them.
    pub errors: Vec<SpfProblem>,
    /// Why it has not, for the player. SPF looks at its own file by itself, but older versions know no other.
    pub note: Option<String>,
}

/// Held while a file is read, changed and written.
static WRITING: Mutex<()> = Mutex::new(());

pub(super) fn writing() -> std::sync::MutexGuard<'static, ()> {
    WRITING.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Writes entries. `None` goes back to SPF's own.
pub(super) fn write(root: &Path, changes: &[(SpfField, Option<SpfValue>)]) -> Result<()> {
    write_all(root, changes, &[])
}

/// The same with outfits of characters.
pub(super) fn write_all(root: &Path, changes: &[(SpfField, Option<SpfValue>)], wear: &[WearChange]) -> Result<()> {
    let invalid = || t!("desktop.spf.file.invalidValue");
    let _writing = writing();
    let mut files: BTreeMap<SpfFile, Ini> = BTreeMap::new();
    let mut put = |(file, section): (SpfFile, &str), key: &str, text: Option<String>| -> Result<()> {
        let ini = match files.entry(file) {
            std::collections::btree_map::Entry::Occupied(known) => known.into_mut(),
            std::collections::btree_map::Entry::Vacant(place) => {
                place.insert(file.read(root)?.unwrap_or_else(|| Ini::new(file.dialect())))
            }
        };
        match text {
            Some(text) => ini.set(section, key, &text),
            None => ini.remove(section, key),
        }
        Ok(())
    };
    for (field, value) in changes {
        let (file, section, key, _) = field.entry();
        let text = value.as_ref().map(|value| field.text(value).with_context(invalid)).transpose()?;
        put((file, section), key, text)?;
    }
    for (pawn, skin) in wear {
        ensure!(skin.is_none_or(|skin| skin > 0 && game_number(pawn).is_some()), invalid());
        put((SpfFile::Stage, WEAR), pawn, skin.map(|skin| skin.to_string()))?;
    }
    files.into_iter().try_for_each(|(file, ini)| ini.write(&root.join(file.name())))
}

/// Has the running game read the files again. The files count also when it cannot be reached.
pub fn hand_over(control: &crate::games::endfield::control_pipe::Control) -> Applied {
    if !control.is_running() {
        return Applied::default();
    }
    match pipe::settings(control) {
        Ok(reply) => Applied { running: true, applied: true, errors: reply.errors, note: None },
        Err(error) if error.remote() == Some("unknown_command") => {
            Applied { running: true, note: Some(t!("desktop.spf.updateForSettings")), ..Default::default() }
        }
        Err(error) => Applied { running: true, note: Some(error.to_string()), ..Default::default() },
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{SpfField::*, *};

    fn folder(files: &[(&str, &str)]) -> tempfile::TempDir {
        let folder = tempfile::tempdir().unwrap();
        for (name, text) in files {
            fs::write(folder.path().join(name), text).unwrap();
        }
        folder
    }

    #[test]
    fn everything_can_be_set_before_the_first_run() {
        let folder = folder(&[]);
        let root = folder.path().join("SPF");
        let first = read(&root);
        assert!(first.is_on(KeepClose) && first.is_on(HideUid) && !first.is_on(HideName));
        assert_eq!((first.number(PanelOpacity), first.number(FpsLimit)), (Some(0.88), None));
        assert_eq!(first.key(PanelKey).unwrap().to_string(), "Insert");
        let changes = [
            (HideUid, Some(false.into())),
            (PauseKey, Some(None.into())),
            (Bloom, Some("off".into())),
            (FpsLimit, Some(60.0.into())),
            (HudKey, Some(SpfKey::parse("Ctrl+F9").into())),
            (PerfOverlay, Some(true.into())),
        ];
        write(&root, &changes).unwrap();
        let text = |name: &str| fs::read_to_string(root.join(name)).unwrap();
        assert_eq!(text("spf.ini"), "[Runtime]\r\nhide_uid=false\r\n\r\n[Hotkeys]\r\ntoggle_global_pause=none\r\n");
        assert_eq!(text("view.ini"), "[picture]\r\nbloom=off\r\nfps_limit=60\r\n\r\n[hud]\r\nhide_key=Ctrl+F9\r\n");
        assert_eq!(text("inspect.ini"), "[perf]\r\noverlay=on\r\n");
        assert!(!root.join("media.ini").exists());
        let saved = read(&root);
        assert_eq!((saved.key(PauseKey), saved.number(FpsLimit), saved.word(Bloom).as_str()), (None, Some(60.), "off"));
        write(&root, &[(FpsLimit, None)]).unwrap();
        assert_eq!(read(&root).number(FpsLimit), None);
    }

    #[test]
    fn the_two_other_uids_follow_until_they_are_set() {
        let folder = folder(&[("spf.ini", "[Runtime]\nhide_uid=false\nhide_uid_photo=true\n")]);
        let settings = read(folder.path());
        assert_eq!([HideUid, HideUidProfile, HideUidPhoto].map(|field| settings.is_on(field)), [false, false, true]);
        assert!(settings.saved(HideUidProfile).is_none());
    }

    #[test]
    fn a_wrong_value_is_told_and_can_be_put_right() {
        let folder = folder(&[
            ("view.ini", "; mine\n[picture]\nbloom=less\nsharpen=2\nextra=1\n"),
            ("spf.ini", "[UI]\nui_scale=9\nfont_size=big\n"),
        ]);
        let settings = read(folder.path());
        let found = SpfProblem { file: "view.ini".into(), line: Some(3), text: "bloom=less".into(), field: Some(Bloom), wear: None };
        assert_eq!(settings.problems, [found]);
        assert_eq!((settings.word(Bloom).as_str(), settings.number(Sharpen)), ("game", Some(2.)));
        // SPF brings this one into range by itself.
        assert_eq!(settings.number(PanelScale), Some(2.5));
        write(folder.path(), &[(Bloom, Some("off".into()))]).unwrap();
        assert!(read(folder.path()).problems.is_empty());
        let text = fs::read_to_string(folder.path().join("view.ini")).unwrap();
        assert_eq!(text, "; mine\n[picture]\nbloom=off\nsharpen=2\nextra=1\n");
    }

    #[test]
    fn the_looks_are_switched_on_one_by_one_and_take_words_numbers_and_colours() {
        let folder = folder(&[("squad.ini", "[squad]\nwet=Dry\noutline_color=FF8040\nlight_color=red\n")]);
        let root = folder.path();
        let first = read(root);
        assert!(LOOKS.iter().all(|field| !first.is_on(*field)));
        assert_eq!((first.word(Wet).as_str(), first.number(Wet), first.word(OutlineColor).as_str()), ("dry", None, "ff8040"));
        assert_eq!((first.word(LightColor).as_str(), first.problems[0].field), ("ffffff", Some(LightColor)));
        assert_eq!((first.word(VoiceLanguage).as_str(), first.number(StageMost)), ("game", Some(4.)));
        let changes = [
            (Squad, Some(true.into())),
            (Wet, Some(0.35.into())),
            (LightColor, Some("80c0ff".into())),
            (WorldWeather, Some("after_rain".into())),
            (VoiceLanguage, Some("English(US)".into())),
            (MotionCast, Some("guests".into())),
        ];
        write(root, &changes).unwrap();
        let text = |name: &str| fs::read_to_string(root.join(name)).unwrap();
        assert_eq!(text("squad.ini"), "[squad]\nwet=0.35\noutline_color=FF8040\nlight_color=80c0ff\nenabled=on\n");
        assert_eq!(text("voice.ini"), "[voice]\r\nlanguage=English(US)\r\n");
        let saved = read(root);
        assert!(saved.is_on(Squad) && !saved.is_on(Voice) && saved.problems.is_empty());
        assert_eq!((saved.number(Wet), saved.word(MotionCast).as_str()), (Some(0.35), "guests"));
    }

    #[test]
    fn a_character_has_an_entry_of_its_own_and_the_others_stay() {
        let stage = "; mine\n[stage]\nmost=2\n[wear]\n; Alf\n1001=100102\n 1002 = 100201 ; Mia\nAlf=3\n[later]\nx=1\n";
        let folder = folder(&[("stage.ini", stage)]);
        let root = folder.path();
        let wear = |pawn: &str, skin: Option<i64>| (pawn.to_owned(), skin);
        let first = read(root);
        assert_eq!(first.wear, BTreeMap::from([(1001, 100_102), (1002, 100_201)]));
        let wrong = (first.problems[0].line, first.problems[0].text.as_str(), first.problems[0].wear.as_deref());
        assert_eq!(wrong, (Some(8), "Alf=3", Some("Alf")));
        let changes = [wear("1002", Some(100_202)), wear("1003", Some(100_301)), wear("Alf", None)];
        write_all(root, &[(Skins, Some(true.into()))], &changes).unwrap();
        write_all(root, &[], &[wear("1001", None)]).unwrap();
        let text = fs::read_to_string(root.join("stage.ini")).unwrap();
        let wanted = "; mine\n[stage]\nmost=2\n[wear]\n; Alf\n 1002 = 100202 ; Mia\n1003=100301\n[later]\nx=1\n\n[skins]\nenabled=on\n";
        assert_eq!(text, wanted);
        let saved = read(root);
        assert!(saved.is_on(Skins) && saved.problems.is_empty() && saved.wear[&1002] == 100_202);
        for refused in [wear("0", Some(1)), wear("Alf", Some(1)), wear("1001", Some(0))] {
            assert!(write_all(root, &[], std::slice::from_ref(&refused)).is_err(), "{refused:?}");
        }
    }

    #[test]
    fn nothing_spf_refuses_is_written_and_a_broken_file_stays() {
        let folder = folder(&[]);
        let refused: [(SpfField, SpfValue); 14] = [
            (Sharpen, 3.5.into()),
            (FpsLimit, 10.0.into()),
            (FpsLimit, "off".into()),
            (Bloom, "on".into()),
            (HideUid, "off".into()),
            (Language, "zh; x".into()),
            (PanelKey, None.into()),
            (AudioVolume, f64::NAN.into()),
            (Lod0, "all".into()),
            (HudKey, SpfKey::parse("PAD_LB+PAD_UP").into()),
            (OutlineColor, "#ffffff".into()),
            (Wet, "wet".into()),
            (WorldTime, "morning".into()),
            (StageMost, 9.0.into()),
        ];
        for (field, value) in refused {
            assert!(write(folder.path(), &[(field, Some(value.clone()))]).is_err(), "{field:?} {value:?}");
        }
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
        for bytes in [vec![0xff, 0xfe, b'x', 0], vec![b'\n'; 70_000]] {
            fs::write(folder.path().join("view.ini"), &bytes).unwrap();
            let settings = read(folder.path());
            assert!(settings.protected(SpfFile::View).unwrap().contains("view.ini") && settings.protected(SpfFile::Main).is_none());
            assert!(write(folder.path(), &[(Bloom, Some("off".into()))]).is_err());
            assert_eq!(fs::read(folder.path().join("view.ini")).unwrap(), bytes);
        }
    }
}
