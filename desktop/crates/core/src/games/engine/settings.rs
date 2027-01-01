//! What a player can set of the engine, in the files it reads beside `d3dx.ini`: the picture, movements and where the
//! dancers stand, video memory, sounds, matches, its own keys and how Wuthering Waves itself looks. They can be changed
//! with and without the game. An entry a file leaves out has the engine's default, so a new file holds only what was set.
//! The camera has rules of its own (`camera`).
//!
//! The add-on for Direct3D 12 had switches for some of this before. There they stay in its own file, `wwmi_dx12.ini`,
//! under the same setting here, beside a few that it alone has, and what it does by itself is no setting at all.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    sync::{Mutex, MutexGuard, PoisonError},
};

use super::{Backend, Engine, support::Support};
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
    /// What the game itself shows, through its objects. Only in Wuthering Waves.
    Game,
    /// The add-on's for Direct3D 12.
    Addon,
}

const ADDON_SECTION: &str = "wwmi-dx12";
const STAGE_SECTION: &str = "stage";
const HUD_SECTION: &str = "hud";
/// Before the id of a single control of the game's interface.
const WIDGET: &str = "widget:";
/// Who stands beside the player's character.
const GUESTS_SECTION: &str = "guests";
/// The longest name of somebody the engine reads.
const LONGEST_NAME: usize = 400;
/// The engine keeps no more rules for controls.
const MOST_WIDGETS: usize = 200;
/// Leaves something of the game as the game has it, like no entry at all.
const GAME: &str = "game";
/// The engine has a place for no more.
const MOST_DANCERS: u32 = 8;

impl EngineFile {
    pub const ALL: [Self; 8] =
        [Self::Display, Self::Stage, Self::Match, Self::Options, Self::Video, Self::Media, Self::Game, Self::Addon];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Display => "mira-display.ini",
            Self::Stage => "mira-stage.ini",
            Self::Match => "mira-match.ini",
            Self::Options => "mira-options.ini",
            Self::Video => "mira-video.ini",
            Self::Media => "mira-media.ini",
            Self::Game => "mira-game.ini",
            Self::Addon => "wwmi_dx12.ini",
        }
    }

    /// The engine refuses the file for a line it does not know, or the section that has it.
    const fn is_strict(self) -> bool {
        matches!(self, Self::Display | Self::Stage | Self::Game)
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

    /// The one of the game has comments behind its values, and colours that begin with a `#`.
    fn reading(self, ini: Ini) -> Ini {
        if self == Self::Game { ini.spaced_comments() } else { ini }
    }

    fn path(self, engine: &Engine) -> Option<PathBuf> {
        if self == Self::Addon { engine.addon.clone() } else { Some(engine.root.join(self.name())) }
    }

    fn read(self, engine: &Engine) -> Result<Option<Loaded>> {
        let Some(path) = self.path(engine) else { return Ok(None) };
        if self != Self::Addon {
            let ini = Ini::read(&path, self.dialect())?;
            return Ok(ini.map(|ini| Loaded { ini: self.reading(ini), encoding: IniFile::default() }));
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
        Self { ini: file.reading(Ini::new(file.dialect())), encoding: wide.unwrap_or_default() }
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
    /// A factor, 1 at first, that the file has in percent.
    Percent { low: f64, high: f64 },
    /// The game's own at first. Otherwise a number, and `off` where that is something else than none.
    Own { low: f64, high: f64, off: bool },
    /// The game's own at first, or `#rrggbb`.
    Colour,
    /// A number, or `off` at first.
    Limit { low: f64, high: f64 },
    /// The first is the default.
    Words(&'static [&'static str]),
    /// Nobody at first, or a name of the game's.
    Name,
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

            /// Section and entry together, for a file whose sections have entries of the same name.
            const fn path(self) -> &'static str {
                match self { $(Self::$name => concat!($section, ".", $key)),* }
            }

            const fn entry(self) -> (EngineFile, &'static str, &'static str, Kind, Addon) {
                match self { $(Self::$name => (EngineFile::$file, $section, $key, $kind, $addon)),* }
            }
        }
    };
}

use Kind::{Colour, Key, Limit, Name, Number, Own, Percent, Switch, Words};

/// An effect of the game's, which a number makes weaker or stronger.
const fn up_to(high: f64) -> Kind {
    Own { low: 0., high, off: true }
}

const fn between(low: f64, high: f64) -> Kind {
    Own { low, high, off: false }
}

const OR_OFF: Kind = Words(&[GAME, OFF]);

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
    OutlineWidth Display "outlines" "width" Percent { low: 0.25, high: 3. }, Addon::Percent("outline_width", 25., 300.);
    /// Mods without a mesh stay while the game traces rays.
    RayTracedMods Addon "" "rt_textures" Switch(false), Addon::Flag("rt_textures", false);

    /// Off while the file is missing.
    Stage Stage "stage" "enabled" Switch(true), Addon::None;
    Loop Stage "stage" "loop" Switch(false), Addon::None;
    Camera Stage "stage" "camera" Switch(true), Addon::None;
    Music Stage "stage" "music" Switch(true), Addon::None;
    Volume Stage "stage" "volume" Number { low: 0., high: 1., default: 0.6 }, Addon::None;
    /// What is left of the game's own sound while the music of a performance plays.
    GameVolume Stage "stage" "game_volume" Number { low: 0., high: 1., default: 0.25 }, Addon::None;
    Speed Stage "stage" "speed" Number { low: 0.25, high: 2., default: 1. }, Addon::None;
    /// Milliseconds the dance waits for a sound that reaches the player late.
    AudioOffset Stage "stage" "audio_offset" Number { low: -2000., high: 2000., default: 0. }, Addon::None;
    Stride Stage "stage" "stride" Number { low: 0., high: 2., default: 1. }, Addon::None;
    Spacing Stage "stage" "spacing" Number { low: 0.25, high: 4., default: 1. }, Addon::None;
    /// Seconds from one pose to the next where a performance jumps.
    Blend Stage "stage" "blend" Number { low: 0., high: 2., default: 0.25 }, Addon::None;
    /// A motion for one is danced by everybody on screen.
    Squad Stage "stage" "squad" Switch(false), Addon::None;
    StopOnMove Stage "stage" "stop_on_move" Switch(true), Addon::None;
    /// Without an entry `swing` in a build that has it, and `live` before.
    Cloth Stage "stage" "cloth" Words(&["swing", "live", "stable", "frozen"]), Addon::None;
    Legs Stage "stage" "legs" Switch(true), Addon::None;
    Faces Stage "stage" "faces" Switch(true), Addon::None;
    /// Finds out by itself which shape keys show which expression.
    GuessFaces Stage "stage" "guess_faces" Switch(true), Addon::None;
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
    /// The smaller levels a texture lacks are made on the card.
    AllMips Video "VideoMemory" "mips" Switch(false), Addon::Flag("tex_mips", false);
    /// Textures whose files are the same are in memory once.
    ShareTextures Addon "" "tex_share" Switch(true), Addon::Flag("tex_share", true);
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

    /// The engine may read and change objects of the game. Nothing below works without it.
    GameObjects Game "game" "objects" Switch(false), Addon::None;

    MotionBlur Game "picture" "motion_blur" up_to(1.), Addon::None;
    RadialBlur Game "picture" "radial_blur" up_to(1.), Addon::None;
    Vignette Game "picture" "vignette" up_to(1.), Addon::None;
    Aberration Game "picture" "chromatic_aberration" up_to(5.), Addon::None;
    LensFlare Game "picture" "lens_flare" up_to(8.), Addon::None;
    Bloom Game "picture" "bloom" up_to(8.), Addon::None;
    DepthOfField Game "picture" "depth_of_field" OR_OFF, Addon::None;
    FilmGrain Game "picture" "film_grain" up_to(1.), Addon::None;
    AllFog Game "picture" "fog" OR_OFF, Addon::None;
    /// Only console variables, for when nothing else has an effect.
    PictureBy Game "picture" "by" Words(&[GAME, "console"]), Addon::None;

    WeatherLook Game "weather" "look" Words(&[GAME, "clear", "dusk", "night", "overcast", "mist"]), Addon::None;
    WeatherAmount Game "weather" "amount" Number { low: 0., high: 1., default: 1. }, Addon::None;
    /// Seconds.
    WeatherBlend Game "weather" "blend" Number { low: 0., high: 30., default: 3. }, Addon::None;
    Sun Game "weather" "sun" up_to(10.), Addon::None;
    SunColour Game "weather" "sun_colour" Colour, Addon::None;
    SunHeight Game "weather" "sun_height" between(-10., 90.), Addon::None;
    SunTurn Game "weather" "sun_turn" between(-360., 360.), Addon::None;
    Sky Game "weather" "sky" up_to(10.), Addon::None;
    Fog Game "weather" "fog" up_to(50.), Addon::None;
    FogColour Game "weather" "fog_colour" Colour, Addon::None;
    FogStart Game "weather" "fog_start" between(0., 5000.), Addon::None;
    Haze Game "weather" "haze" up_to(20.), Addon::None;
    Clouds Game "weather" "clouds" OR_OFF, Addon::None;
    /// Stops.
    Brightness Game "weather" "brightness" between(-4., 4.), Addon::None;
    /// Kelvin.
    Warmth Game "weather" "warmth" between(1500., 15_000.), Addon::None;
    Saturation Game "weather" "saturation" up_to(2.), Addon::None;
    Rain Game "weather" "rain" up_to(1.), Addon::None;
    Snow Game "weather" "snow" up_to(1.), Addon::None;
    Wetness Game "weather" "wetness" up_to(1.), Addon::None;

    /// Percent of the effects that are shown, here and for the interface.
    OwnEffects Game "effects" "own" up_to(100.), Addon::None;
    SceneryEffects Game "effects" "scenery" up_to(100.), Addon::None;

    HudAll Game "hud" "all" up_to(100.), Addon::None;
    Minimap Game "hud" "minimap" up_to(100.), Addon::None;
    Quests Game "hud" "quests" up_to(100.), Addon::None;
    Chat Game "hud" "chat" up_to(100.), Addon::None;
    Team Game "hud" "team" up_to(100.), Addon::None;
    Hints Game "hud" "hints" up_to(100.), Addon::None;
    Damage Game "hud" "damage" up_to(100.), Addon::None;

    VoiceLanguage Game "voice" "language" Words(&[GAME, "zh", "en", "ja", "ko"]), Addon::None;
    /// Plays a line of a voice after a change.
    VoiceConfirm Game "voice" "confirm" Switch(true), Addon::None;

    /// Characters stay whole near the camera, as with `no_fade` of the camera, which needs no objects of the game. This one
    /// is for those who write the file.
    CloseUp Game "closeup" "fade" Words(&[GAME, OFF, "always"]), Addon::None;

    /// Doubles of the player's character, in the places nobody else has.
    GuestCount Game "guests" "count" up_to(3.), Addon::None;
    Guest1 Game "guests" "guest1" Name, Addon::None;
    Guest2 Game "guests" "guest2" Name, Addon::None;
    Guest3 Game "guests" "guest3" Name, Addon::None;
    Formation Game "guests" "formation" Words(&["line", "arc", "behind"]), Addon::None;
    /// Metres from one to the next.
    GuestDistance Game "guests" "distance" Number { low: 0.6, high: 5., default: 1.2 }, Addon::None;
    /// Sends all of them off and calls them back.
    GuestsKey Game "guests" "key" PLAIN, Addon::None;
}

const OFF: &str = "off";

/// A person as the engine writes the name, or the path of a mesh: one word.
fn is_name(text: &str) -> bool {
    (1..=LONGEST_NAME).contains(&text.len()) && !text.contains(|letter: char| letter.is_control() || matches!(letter, ' ' | '*'))
}

/// `#rrggbb`.
fn is_colour(text: &str) -> bool {
    text.strip_prefix('#').is_some_and(|digits| digits.len() == 6 && digits.bytes().all(|digit| digit.is_ascii_hexdigit()))
}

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
    /// The places beside the player's character that can have somebody by name.
    pub const GUESTS: [Self; 3] = [Self::Guest1, Self::Guest2, Self::Guest3];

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

    /// It came with the pace, the steps and the hair of performances, which is later still.
    pub(super) const fn needs_pace(self) -> bool {
        matches!(
            self,
            Self::GameVolume | Self::Speed | Self::AudioOffset | Self::Stride | Self::Spacing | Self::Blend | Self::GuessFaces
        )
    }

    /// It is about who stands beside the player's character, which came after the rest of what the game itself shows.
    pub(super) fn needs_guests(self) -> bool {
        self.section(EngineFile::Game) == Some(GUESTS_SECTION)
    }

    /// The name in the engine's file.
    pub const fn key(self) -> &'static str {
        self.entry().2
    }

    /// The section it is in, for an entry of this file.
    pub(super) fn section(self, file: EngineFile) -> Option<&'static str> {
        let (own, section, ..) = self.entry();
        (own == file).then_some(section)
    }

    /// The name of its text: the one in the file, unless another entry has it as well.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Sounds => "sounds",
            Self::Videos => "videos",
            Self::OutlineWidth => "outline_width",
            Self::AllMips => "all_mips",
            _ if matches!(self.entry().0, EngineFile::Game) => self.path(),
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

    /// The smallest and the largest number it takes in the engine's file.
    pub const fn range(self) -> Option<[f64; 2]> {
        match self.entry().3 {
            Number { low, high, .. } | Percent { low, high } | Own { low, high, .. } | Limit { low, high } => Some([low, high]),
            _ => None,
        }
    }

    /// Something of the game that can also be taken away as a whole.
    pub const fn turns_off(self) -> bool {
        matches!(self.entry().3, Own { off: true, .. })
    }

    /// Whether the key can be pressed with others.
    pub(super) fn takes_modifiers(self, backend: Backend) -> bool {
        self.file(backend) != Some(EngineFile::Addon) && self.entry().3 == Key { chord: true }
    }

    pub fn default_value(self) -> EngineValue {
        match self.entry().3 {
            Switch(on) => on.into(),
            Number { default, .. } => default.into(),
            Percent { .. } => 1.0.into(),
            Words(words) => words[0].into(),
            Own { .. } | Colour => GAME.into(),
            Limit { .. } | Name => OFF.into(),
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
            Percent { low, high } => {
                let factor = text.parse::<f64>().ok()? / 100.;
                (low..=high).contains(&factor).then(|| factor.into())
            }
            Own { off: true, .. } if text.eq_ignore_ascii_case(OFF) => Some(OFF.into()),
            Own { low, high, .. } => text.parse().ok().filter(|value| (low..=high).contains(value)).map(EngineValue::Number),
            Colour => is_colour(text).then(|| text.to_ascii_lowercase().as_str().into()),
            Words(words) => words.iter().find(|word| word.eq_ignore_ascii_case(text)).map(|word| (*word).into()),
            Limit { .. } if text.eq_ignore_ascii_case(OFF) || text == "0" => Some(OFF.into()),
            // A smaller one than is offered here still counts.
            Limit { .. } => text.parse().ok().filter(|value: &f64| *value > 0.).map(EngineValue::Number),
            Name if text.eq_ignore_ascii_case(OFF) => Some(OFF.into()),
            Name => is_name(text).then(|| text.into()),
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
            (Number { low, high, .. } | Own { low, high, .. }, EngineValue::Number(number)) if (low..=high).contains(number) => {
                number_text(*number)
            }
            (Percent { low, high }, EngineValue::Number(number)) if (low..=high).contains(number) => number_text(number * 100.),
            (Own { off: true, .. }, EngineValue::Word(word)) if word == OFF => word.clone(),
            (Colour, EngineValue::Word(word)) if is_colour(word) => word.to_ascii_lowercase(),
            (Words(words), EngineValue::Word(word)) if words.contains(&word.as_str()) => word.clone(),
            (Limit { .. }, EngineValue::Word(word)) if word == OFF => word.clone(),
            (Limit { low, high }, EngineValue::Number(number)) if (low..=high).contains(number) => number_text(number.round()),
            (Name, EngineValue::Word(name)) if is_name(name) => name.clone(),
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

/// What a single control of the game's interface does whatever group it is in.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WidgetRule {
    /// It stays when its group goes.
    Show,
    /// Percent of its opacity, 0 to hide it.
    Opacity(f64),
}

impl WidgetRule {
    fn parse(text: &str) -> Option<Self> {
        match text.to_ascii_lowercase().as_str() {
            "show" => Some(Self::Show),
            OFF => Some(Self::Opacity(0.)),
            text => text.parse().ok().filter(|percent| (0.0..=100.).contains(percent)).map(Self::Opacity),
        }
    }

    fn text(self) -> String {
        match self {
            Self::Show => "show".into(),
            Self::Opacity(percent) if percent < 0.5 => OFF.into(),
            Self::Opacity(percent) => number_text(percent.min(100.).round()),
        }
    }
}

/// The control an entry of the interface is about.
fn widget_of(key: &str) -> Option<&str> {
    let is_one = key.get(..WIDGET.len()).is_some_and(|start| start.eq_ignore_ascii_case(WIDGET));
    is_one.then(|| key[WIDGET.len()..].trim()).filter(|id| !id.is_empty())
}

/// A line the engine cannot use. In a strict file it makes the whole of it void, or the section it is in.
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
    /// Single controls of the game's interface, by their ids.
    pub widgets: BTreeMap<String, WidgetRule>,
    /// Hair and clothes swing on springs of the engine's own unless the file says otherwise.
    swings: bool,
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
            _ if field == EngineField::Cloth && !self.swings => "live".into(),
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

    /// Who was asked for by name, with the place.
    pub fn guests(&self) -> impl Iterator<Item = (EngineField, String)> {
        let asked = EngineField::GUESTS.into_iter().map(|place| (place, self.word(place)));
        asked.filter(|(_, name)| name != OFF)
    }

    /// How many doubles of the player's character there can be beside them.
    pub fn doubles(&self) -> usize {
        let free = EngineField::GUESTS.len() - self.guests().count();
        (self.number(EngineField::GuestCount).max(0.) as usize).min(free)
    }
}

/// Lines of a strict file beside those the engine knows, and entries that are there twice.
fn strangers(file: EngineFile, ini: &Ini) -> Vec<EngineProblem> {
    if file == EngineFile::Game {
        return strangers_of_game(ini);
    }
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

/// The same for what the game itself shows, where the last of two entries counts, and a newer build may have sections
/// that are not known here.
fn strangers_of_game(ini: &Ini) -> Vec<EngineProblem> {
    let file = EngineFile::Game;
    let problem = |line: usize, text: String| EngineProblem { file, line: line + 1, text, field: None };
    let mut found: Vec<_> = ini.strangers().into_iter().map(|(line, text)| problem(line, text.to_owned())).collect();
    let of = |section: &str| {
        let fields = EngineField::ALL.iter().map(|field| field.entry());
        fields.filter(move |(own, name, ..)| *own == file && section.eq_ignore_ascii_case(name)).map(|entry| entry.2).collect::<Vec<_>>()
    };
    for (section, entries) in ini.sections() {
        let known = of(section);
        let is_hud = section.eq_ignore_ascii_case(HUD_SECTION);
        let is_known = |key: &str| known.iter().any(|own| key.eq_ignore_ascii_case(own)) || is_hud && widget_of(key).is_some();
        let strange = entries.into_iter().filter(|entry| !known.is_empty() && !is_known(entry.key));
        found.extend(strange.map(|entry| problem(entry.line, format!("{}={}", entry.key, entry.value))));
    }
    found
}

/// Entries the build is too old for. It would refuse the whole file because of one.
fn is_too_new(field: EngineField, value: &EngineValue, backend: Backend, support: Support) -> bool {
    let takes_file = match field.file(backend) {
        Some(EngineFile::Stage) => support.motion,
        Some(EngineFile::Display) => support.display,
        _ => false,
    };
    let swings = field == EngineField::Cloth && *value == EngineValue::from("swing");
    takes_file && (!support.takes(field, backend) || swings && !support.pace)
}

pub fn read(engine: &Engine) -> EngineSettings {
    let support = engine.support();
    let mut settings = EngineSettings { backend: engine.backend, swings: support.pace, ..Default::default() };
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
            if file == EngineFile::Game && entry.value.eq_ignore_ascii_case(GAME) {
                continue;
            }
            let value = if file == EngineFile::Addon { field.parse_addon(entry.value) } else { field.parse(entry.value) };
            match value.filter(|value| !is_too_new(*field, value, engine.backend, support)) {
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
        if file == EngineFile::Game {
            for entry in loaded.ini.section(HUD_SECTION) {
                let Some(id) = widget_of(entry.key) else { continue };
                if entry.value.eq_ignore_ascii_case(GAME) {
                    settings.widgets.remove(&id.to_ascii_lowercase());
                } else if let Some(rule) = WidgetRule::parse(entry.value) {
                    settings.widgets.insert(id.to_ascii_lowercase(), rule);
                } else {
                    let text = format!("{}={}", entry.key, entry.value);
                    settings.problems.push(EngineProblem { file, line: entry.line + 1, text, field: None });
                }
            }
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

/// Writes what single controls of the game's interface do. Nothing leaves one to its group.
pub(super) fn write_widgets(engine: &Engine, rules: &[(String, Option<WidgetRule>)]) -> Result<()> {
    let _writing = writing();
    let file = EngineFile::Game;
    let mut loaded = match file.read(engine)? {
        Some(loaded) => loaded,
        None if rules.iter().all(|(_, rule)| rule.is_none()) => return Ok(()),
        None => Loaded::new(file),
    };
    for (id, rule) in rules {
        // As the engine writes an id: one word, without what an entry or a comment begins with.
        let is_id = !id.is_empty() && !id.contains([' ', '\t', '\r', '\n', '=', ';']);
        ensure!(is_id, t!("desktop.engine.file.invalidValue"));
        let key = format!("{WIDGET}{id}");
        match rule {
            Some(rule) => loaded.ini.set(HUD_SECTION, &key, &rule.text()),
            None => loaded.ini.remove(HUD_SECTION, &key),
        }
    }
    let count = loaded.ini.section(HUD_SECTION).iter().filter(|entry| widget_of(entry.key).is_some()).count();
    ensure!(count <= MOST_WIDGETS, t!("desktop.engine.game.widgets.tooMany", count = MOST_WIDGETS));
    let path = file.path(engine).ok_or_else(|| Error::msg(t!("desktop.engine.notes.gameMissing")))?;
    loaded.write(file, &path)
}

/// The same file once more. The engine leaves the game's objects alone after a crash until it is saved again.
pub(super) fn touch(engine: &Engine, file: EngineFile) -> Result<()> {
    let _writing = writing();
    let (Some(loaded), Some(path)) = (file.read(engine)?, file.path(engine)) else { return Ok(()) };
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
        // Leaving something to the game and having no entry for it are the same.
        let value = value.as_ref().filter(|value| **value != EngineValue::from(GAME));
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
    use super::{
        super::tests::{engine, newest},
        EngineField::*,
        *,
    };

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
        let refused: [(EngineField, EngineValue); 14] = [
            (LightBrightness, 11.0.into()),
            (Volume, f64::NAN.into()),
            (Cloth, "soft".into()),
            (HideUid, "on".into()),
            (ModsKey, EngineValue::Key(Some("ctrl; x".into()))),
            (ModsKey, EngineValue::Key(Some(" ".into()))),
            (CameraFov, 61.0.into()),
            (Speed, 0.2.into()),
            (OutlineWidth, 3.5.into()),
            (Bloom, 8.5.into()),
            (Bloom, "none".into()),
            (SunHeight, "off".into()),
            (SunColour, "#ff88".into()),
            (WeatherLook, "storm".into()),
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
    fn what_a_build_is_too_old_for_is_told_and_can_be_taken_out() {
        let folder = tempfile::tempdir().unwrap();
        let newer = newest(folder.path());
        write(&newer, &[(Stage, Some(true.into())), (Speed, Some(1.25.into())), (OutlineWidth, Some(1.5.into()))]).unwrap();
        assert!(folder.path().join("mira-display.ini").exists() && read(&newer).problems.is_empty());
        assert_eq!((read(&newer).word(Cloth).as_str(), read(&newer).number(OutlineWidth)), ("swing", 1.5));
        write(&newer, &[(Cloth, Some("swing".into()))]).unwrap();
        let wide: Vec<u8> = "mira-display.ini".encode_utf16().flat_map(u16::to_le_bytes).collect();
        fs::write(folder.path().join("d3d11.dll"), [wide, b"mira-rigs".to_vec()].concat()).unwrap();
        let older = Engine { runtime: Some(folder.path().join("d3d11.dll")), ..newer.clone() };
        let settings = read(&older);
        let told: Vec<_> = settings.problems.iter().filter_map(|problem| problem.field).collect();
        assert_eq!(told, [OutlineWidth, Speed, Cloth]);
        assert_eq!((settings.word(Cloth).as_str(), settings.number(Speed)), ("live", 1.));
        write(&older, &told.iter().map(|field| (*field, None)).collect::<Vec<_>>()).unwrap();
        assert!(read(&older).problems.is_empty() && read(&older).is_on(Stage));
        assert_eq!(read(&newer).word(Cloth), "swing");
    }

    #[test]
    fn how_the_game_looks_is_written_as_the_engine_reads_it() {
        let folder = tempfile::tempdir().unwrap();
        let engine = newest(folder.path());
        let file = folder.path().join("mira-game.ini");
        let changes = [
            (GameObjects, Some(true.into())),
            (Bloom, Some("off".into())),
            (LensFlare, Some(2.5.into())),
            (WeatherLook, Some("mist".into())),
            (SunColour, Some("#FF8800".into())),
            (HudAll, Some("game".into())),
        ];
        write(&engine, &changes).unwrap();
        write_widgets(&engine, &[("wbp_main_c|wbp_map_c".into(), Some(WidgetRule::Show)), ("wbp_x".into(), Some(WidgetRule::Opacity(0.)))]).unwrap();
        let expected = "[game]\r\nobjects=on\r\n\r\n[picture]\r\nbloom=off\r\nlens_flare=2.5\r\n\r\n[weather]\r\nlook=mist\r\n\
            sun_colour=#ff8800\r\n\r\n[hud]\r\nwidget:wbp_main_c|wbp_map_c=show\r\nwidget:wbp_x=off\r\n";
        assert_eq!(fs::read_to_string(&file).unwrap(), expected);
        let saved = read(&engine);
        assert!(saved.is_on(GameObjects) && saved.word(Bloom) == "off" && saved.number(LensFlare) == 2.5 && saved.word(Vignette) == "game");
        assert_eq!((saved.word(SunColour).as_str(), saved.number(WeatherAmount), saved.widgets.len()), ("#ff8800", 1., 2));
        // Back to the game's own is the same as no entry.
        write(&engine, &[(Bloom, Some("game".into())), (WeatherLook, None)]).unwrap();
        write_widgets(&engine, &[("wbp_x".into(), None)]).unwrap();
        assert!(read(&engine).saved(Bloom).is_none() && read(&engine).word(WeatherLook) == "game");
        assert_eq!(read(&engine).widgets, BTreeMap::from([("wbp_main_c|wbp_map_c".to_owned(), WidgetRule::Show)]));
        assert!(write_widgets(&engine, &[("two words".into(), Some(WidgetRule::Show))]).is_err());

        // The names of two sections are the same, a comment needs a blank, and a newer build may have more sections.
        let own = "[Game]\nobjects = on ; mine\n[picture]\nFog = off\nbloom=12\n[weather]\nfog=2\nsun_colour=#00ff00 ; green\n\
            glow=1\n[hud]\nwidget:a=50\nwidget:b=loud\nminimap=game\n[later]\ncount=2\nnonsense\n";
        fs::write(&file, own).unwrap();
        let settings = read(&engine);
        assert!(settings.is_on(GameObjects) && settings.word(AllFog) == "off" && settings.number(Fog) == 2.);
        assert_eq!((settings.word(SunColour).as_str(), settings.saved(Minimap)), ("#00ff00", None));
        assert_eq!(settings.widgets, BTreeMap::from([("a".to_owned(), WidgetRule::Opacity(50.))]));
        let found: Vec<_> = settings.problems.iter().map(|problem| (problem.line, problem.field)).collect();
        assert_eq!(found, [(5, Some(Bloom)), (9, None), (12, None), (16, None)]);
        write(&engine, &[(SunColour, Some("#0000ff".into()))]).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), own.replace("#00ff00", "#0000ff"));
    }

    #[test]
    fn who_stands_beside_the_character_is_a_number_of_doubles_and_names() {
        let folder = tempfile::tempdir().unwrap();
        let engine = newest(folder.path());
        let file = folder.path().join("mira-game.ini");
        write(&engine, &[(GuestCount, Some(3.0.into())), (Guest2, Some("/Game/Role/Anna.Anna".into())), (Formation, Some("arc".into()))]).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "[guests]\r\ncount=3\r\nguest2=/Game/Role/Anna.Anna\r\nformation=arc\r\n");
        let settings = read(&engine);
        // Somebody by name takes the place of a double.
        assert_eq!((settings.doubles(), settings.guests().collect::<Vec<_>>()), (2, vec![(Guest2, "/Game/Role/Anna.Anna".to_owned())]));
        assert_eq!((settings.number(GuestDistance), settings.word(Guest1).as_str()), (1.2, "off"));
        assert!(write(&engine, &[(Guest1, Some("two words".into()))]).is_err());
        write(&engine, &[(GuestCount, None), (Guest2, None)]).unwrap();
        assert!(read(&engine).doubles() == 0 && read(&engine).guests().next().is_none());
        fs::write(&file, "[guests]\ncount=off\nguest1=off\nguest3=game\nformation=ring\nkey=F9\n").unwrap();
        let settings = read(&engine);
        assert_eq!((settings.doubles(), settings.guests().count(), settings.key(GuestsKey).as_deref()), (0, 0, Some("F9")));
        assert_eq!(settings.problems.iter().map(|problem| problem.field).collect::<Vec<_>>(), [Some(Formation)]);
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
