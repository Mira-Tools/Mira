//! How EFMR plays performances: `efmr-motion.ini`, and the folder with the works (`native/efmr/docs/motion.md`). EFMR
//! drops the whole file for one entry it cannot read, so nothing it would refuse is written.

use std::{collections::BTreeMap, path::Component};

use super::{
    runtime_version::{Version, at_least},
    settings_file::{Document, Extent, FileFault, lines_of, save, scan},
};
use crate::{games::mmd::{MotionSets, Reader}, prelude::*, support::js};

const FILE: &str = "efmr-motion.ini";
const SECTION: &str = "[motion]";
/// EFMR keeps the places of dancers in the file as well.
const MAX_BYTES: usize = 8192;
/// The first runtime that plays them.
pub const SINCE: Version = [1, 1, 0, 368];
const SKIRTS: Version = [1, 1, 0, 398];
/// Dancers can be put elsewhere.
const PLACES: Version = [1, 1, 0, 417];
/// Characters from outside the squad join in.
const STAND_INS: Version = [1, 1, 0, 419];
/// The mouse pulls parts of a dancer.
const DRAG: Version = [1, 1, 0, 420];
/// How many dancers can be named beside the character the player moves.
pub const PARTNERS: usize = 7;
const READER: Reader = Reader { converted: Some("efmotion"), texts: "desktop.efmr.motion" };

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Switch(bool),
    Number { low: f64, high: f64, default: f64 },
    /// The name of a folder beside EFMR.
    Name,
    /// Parts of names of bones, or `auto`.
    Bones,
    /// Names of characters in the game's files. An empty text stands for nobody, which the file has no word for.
    Cast,
    Key,
}

macro_rules! fields {
    ($($(#[$note:meta])* $name:ident $key:literal $since:expr, $kind:expr;)*) => {
        /// An entry of the file.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase")]
        pub enum MotionField { $($(#[$note])* $name),* }

        impl MotionField {
            pub const ALL: &'static [Self] = &[$(Self::$name),*];

            /// The name in the file, and of its texts below `desktop.efmr.motion`.
            pub const fn key(self) -> &'static str {
                match self { $(Self::$name => $key),* }
            }

            const fn since(self) -> Version {
                match self { $(Self::$name => $since),* }
            }

            const fn kind(self) -> Kind {
                match self { $(Self::$name => $kind),* }
            }
        }
    };
}

use Kind::{Bones, Cast, Key, Name, Number, Switch};

fields! {
    Enabled "enabled" SINCE, Switch(true);
    Folder "folder" SINCE, Name;
    Camera "camera" SINCE, Switch(true);
    Face "face" SINCE, Switch(true);
    Music "music" SINCE, Switch(true);
    Volume "volume" SINCE, Number { low: 0., high: 1., default: 0.6 };
    /// The whole squad dances a work for one.
    Squad "squad" SINCE, Switch(false);
    /// Dancers 2 and up, for works that name none.
    Partners "cast" STAND_INS, Cast;
    /// Who is not in the squad comes for the dance.
    StandIns "stand_ins" STAND_INS, Switch(true);
    /// A dancer who was moved stands on the ground there.
    PlaceGround "place_ground" PLACES, Switch(true);
    Repeat "loop" SINCE, Switch(false);
    StopOnMove "stop_on_move" SINCE, Switch(true);
    StopInFight "stop_in_fight" SINCE, Switch(true);
    /// Seconds into the show and out of it.
    Fade "fade" SINCE, Number { low: 0., high: 5., default: 0.4 };
    CameraDistance "camera_distance" SINCE, Number { low: 0.25, high: 4., default: 1. };
    /// Metres.
    CameraHeight "camera_height" SINCE, Number { low: -2., high: 2., default: 0. };
    /// Degrees on top of the work's own.
    CameraFov "camera_fov" SINCE, Number { low: -60., high: 60., default: 0. };
    /// Skirts that the game's cloth does not move swing around the legs.
    Skirt "skirt" SKIRTS, Switch(true);
    SkirtBones "skirt_bones" SKIRTS, Bones;
    SkirtFollow "skirt_follow" SKIRTS, Number { low: 0., high: 2., default: 1.12 };
    SkirtGravity "skirt_gravity" SKIRTS, Number { low: 0., high: 1., default: 0.2 };
    SkirtSmoothing "skirt_smoothing" SKIRTS, Number { low: 0., high: 0.95, default: 0.2 };
    SkirtRadius "skirt_radius" SKIRTS, Number { low: 0., high: 2., default: 0.95 };
    PlayKey "play" SINCE, Key;
    PauseKey "pause" SINCE, Key;
    PreviousKey "previous" SINCE, Key;
    NextKey "next" SINCE, Key;
    /// Chooses what the other keys move: the stage, then one dancer after another.
    PlaceNextKey "place_next" PLACES, Key;
    PlaceLeftKey "place_left" PLACES, Key;
    PlaceRightKey "place_right" PLACES, Key;
    PlaceForwardKey "place_forward" PLACES, Key;
    PlaceBackKey "place_back" PLACES, Key;
    PlaceUpKey "place_up" PLACES, Key;
    PlaceDownKey "place_down" PLACES, Key;
    PlaceTurnLeftKey "place_turn_left" PLACES, Key;
    PlaceTurnRightKey "place_turn_right" PLACES, Key;
    PlaceResetKey "place_reset" PLACES, Key;
    /// Pulls the part of a dancer under the cursor along, usually a button of the mouse.
    DragKey "drag" DRAG, Key;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MotionValue {
    Switch(bool),
    Number(f64),
    Word(String),
}

impl From<bool> for MotionValue {
    fn from(on: bool) -> Self {
        Self::Switch(on)
    }
}

impl From<f64> for MotionValue {
    fn from(number: f64) -> Self {
        Self::Number(number)
    }
}

impl From<&str> for MotionValue {
    fn from(word: &str) -> Self {
        Self::Word(word.to_owned())
    }
}

impl MotionField {
    /// Keys for what plays.
    pub const PLAY_KEYS: [Self; 4] = [Self::PlayKey, Self::PauseKey, Self::PreviousKey, Self::NextKey];
    /// Keys that put dancers elsewhere, each with its place on the numeric pad.
    pub const PLACE_KEYS: [(Self, &str); 10] = [
        (Self::PlaceNextKey, "decimal"),
        (Self::PlaceLeftKey, "numpad4"),
        (Self::PlaceRightKey, "numpad6"),
        (Self::PlaceForwardKey, "numpad8"),
        (Self::PlaceBackKey, "numpad5"),
        (Self::PlaceUpKey, "numpad9"),
        (Self::PlaceDownKey, "numpad3"),
        (Self::PlaceTurnLeftKey, "numpad7"),
        (Self::PlaceTurnRightKey, "numpad1"),
        (Self::PlaceResetKey, "numpad0"),
    ];

    /// Every key of the file.
    pub fn keys() -> impl Iterator<Item = Self> {
        Self::ALL.iter().copied().filter(|field| field.kind() == Key)
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|field| field.key() == key)
    }

    pub fn default_value(self) -> MotionValue {
        match self.kind() {
            Switch(on) => on.into(),
            Number { default, .. } => default.into(),
            Name => "Motions".into(),
            Bones => "auto".into(),
            Cast => "".into(),
            Key => "off".into(),
        }
    }

    fn parse(self, text: &str) -> Option<MotionValue> {
        match self.kind() {
            Switch(_) => match text {
                "on" => Some(true.into()),
                "off" => Some(false.into()),
                _ => None,
            },
            Number { low, high, .. } => text.parse::<f64>().ok().filter(|value| (low..=high).contains(value)).map(Into::into),
            Name => is_folder(text).then(|| text.into()),
            Bones => is_bones(text).then(|| text.into()),
            Cast => is_cast(text).then(|| text.into()),
            Key => (!text.is_empty()).then(|| text.into()),
        }
    }

    /// A change as it is written, or nothing when EFMR would refuse it.
    fn text(self, value: &MotionValue) -> Option<String> {
        let text = match value {
            MotionValue::Switch(on) => if *on { "on" } else { "off" }.to_owned(),
            MotionValue::Number(number) => js::number((number * 1000.).round() / 1000.),
            MotionValue::Word(word) => word.trim().to_owned(),
        };
        (!text.contains(['\r', '\n'])).then_some(())?;
        self.parse(&text).map(|_| text)
    }
}

/// A single name, so that nothing outside of EFMR's folder is read.
fn is_folder(name: &str) -> bool {
    !name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
        && matches!(Path::new(name).components().collect::<Vec<_>>()[..], [Component::Normal(_)])
}

/// EFMR compares names of bones without blanks and underscores.
pub(super) fn is_bone(name: &str) -> bool {
    name.chars().any(|letter| !letter.is_whitespace() && letter != '_')
}

fn is_cast(text: &str) -> bool {
    let is_name = |name: &str| {
        let name = name.trim();
        (1..=64).contains(&name.len()) && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    };
    text.split(',').count() <= PARTNERS && text.split(',').all(is_name)
}

fn is_bones(text: &str) -> bool {
    text == "auto" || !text.is_empty() && text.split(',').all(is_bone)
}

/// What can be set of performances, as the file has it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MotionSettings {
    values: BTreeMap<MotionField, MotionValue>,
    /// EFMR ignores the file, and nothing can be changed.
    pub fault: Option<FileFault>,
}

impl MotionSettings {
    /// Nothing for an entry the installed EFMR does not read.
    pub fn get(&self, field: MotionField) -> Option<&MotionValue> {
        self.values.get(&field)
    }

    pub fn has(&self, field: MotionField) -> bool {
        self.values.contains_key(&field)
    }

    pub fn is_on(&self, field: MotionField) -> bool {
        self.get(field) == Some(&MotionValue::Switch(true))
    }

    pub fn number(&self, field: MotionField) -> f64 {
        match self.get(field) {
            Some(MotionValue::Number(number)) => *number,
            _ => 0.,
        }
    }

    pub fn word(&self, field: MotionField) -> &str {
        match self.get(field) {
            Some(MotionValue::Word(word)) => word,
            _ => "",
        }
    }

    /// The field that has a key, other than `field` itself.
    pub fn key_owner(&self, field: MotionField, key: &str) -> Option<MotionField> {
        MotionField::keys().find(|other| *other != field && key != "off" && self.word(*other) == key)
    }

    /// The names of dancers 2 and up, as the game's files have them.
    pub fn partners(&self) -> Vec<&str> {
        self.word(MotionField::Partners).split(',').map(str::trim).filter(|name| !name.is_empty()).collect()
    }
}

struct Current {
    document: Option<Document>,
    values: BTreeMap<MotionField, MotionValue>,
}

fn read_file(root: &Path) -> std::result::Result<Current, FileFault> {
    let mut values: BTreeMap<_, _> = MotionField::ALL.iter().map(|field| (*field, field.default_value())).collect();
    let Some(lines) = lines_of(root, FILE, MAX_BYTES)? else { return Ok(Current { document: None, values }) };
    let fault = |line: usize| FileFault { file: FILE, line: Some(line) };
    let mut positions = Vec::new();
    for entry in scan(&lines, SECTION).map_err(fault)? {
        // An entry of a newer EFMR stays as it is.
        if let Some(field) = MotionField::from_key(entry.name) {
            let value = field.parse(entry.value).ok_or_else(|| fault(entry.line + 1))?;
            let taken = |other: &MotionField| *other != field && values.get(other) == Some(&value);
            if field.kind() == Key && value != MotionValue::from("off") && MotionField::keys().any(|other| taken(&other)) {
                return Err(fault(entry.line + 1));
            }
            values.insert(field, value);
        }
        positions.push((entry.name.to_owned(), entry.line));
    }
    let document = Document::new(lines, positions).map_err(fault)?;
    Ok(Current { document: Some(document), values })
}

/// What the EFMR of `version` reads. Nothing when it plays no performances.
pub fn read(root: &Path, version: Option<&str>) -> Option<MotionSettings> {
    at_least(version, SINCE).then(|| match read_file(root) {
        Ok(Current { mut values, .. }) => {
            values.retain(|field, _| at_least(version, field.since()));
            MotionSettings { values, fault: None }
        }
        Err(fault) => MotionSettings { fault: Some(fault), ..Default::default() },
    })
}

/// Writes entries. `None` goes back to EFMR's own value.
pub fn write(root: &Path, changes: &[(MotionField, Option<MotionValue>)], version: Option<&str>) -> Result<()> {
    let invalid = || Error::msg(t!("backend.efmr.invalidValue"));
    let Current { document, mut values } = read_file(root)?;
    let mut document = match document {
        Some(document) => document,
        None => Document::new(vec![format!("{SECTION}\r"), String::new()], []).unwrap_or_default(),
    };
    for (field, value) in changes {
        ensure!(at_least(version, field.since()), invalid());
        match value {
            Some(value) => {
                let text = field.text(value).ok_or_else(invalid)?;
                document.set(field.key(), &text, Extent::Line);
                values.insert(*field, value.clone());
            }
            None => {
                document.remove(field.key());
                values.insert(*field, field.default_value());
            }
        }
    }
    let settings = MotionSettings { values, fault: None };
    // EFMR has more keys there than are set here.
    let entries = scan(&document.lines, SECTION).unwrap_or_default();
    let is_key = |name: &str| MotionField::from_key(name).is_none_or(|field| field.kind() == Key);
    let doubled = MotionField::keys().map(|field| (field, settings.word(field))).filter(|(_, key)| *key != "off").any(
        |(field, key)| entries.iter().any(|entry| entry.name != field.key() && entry.value == key && is_key(entry.name)),
    );
    ensure!(!doubled, t!("backend.efmr.optionsKeyTaken"));
    save(root, FILE, &document.text(), MAX_BYTES)
}

/// The folder with the works.
pub fn folder(root: &Path) -> PathBuf {
    let values = read_file(root).map(|current| current.values).unwrap_or_default();
    let settings = MotionSettings { values, fault: None };
    root.join(Some(settings.word(MotionField::Folder)).filter(|name| !name.is_empty()).unwrap_or("Motions"))
}

/// The works as the folder has them, by name.
pub fn works(root: &Path) -> MotionSets {
    READER.works(&folder(root))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{MotionField::*, *};

    const NEW: Option<&str> = Some("1.1.0.414");

    #[test]
    fn a_change_touches_its_entry_alone_and_a_new_file_has_nothing_else() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let text = || fs::read_to_string(root.join(FILE)).unwrap();
        assert!(read(root, NEW).unwrap().is_on(Camera));
        write(root, &[(Volume, Some(0.35.into())), (Squad, Some(true.into()))], NEW).unwrap();
        assert_eq!(text(), "[motion]\r\nvolume=0.35\r\nsquad=on\r\n");
        fs::write(root.join(FILE), "; mine\n[motion]\n  volume =  0.5\nnewer=1\n# keys\nplay=f6\n").unwrap();
        write(root, &[(Volume, Some(1.0.into())), (Face, Some(false.into())), (SkirtFollow, Some(1.5.into()))], NEW).unwrap();
        assert_eq!(text(), "; mine\n[motion]\n  volume =  1\nnewer=1\n# keys\nplay=f6\nface=off\nskirt_follow=1.5\n");
        write(root, &[(PlayKey, None), (Volume, None)], NEW).unwrap();
        assert_eq!(text(), "; mine\n[motion]\nnewer=1\n# keys\nface=off\nskirt_follow=1.5\n");
        let settings = read(root, NEW).unwrap();
        assert_eq!((settings.number(Volume), settings.is_on(Face), settings.word(PlayKey)), (0.6, false, "off"));
    }

    #[test]
    fn nothing_efmr_would_refuse_is_written() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let refused: [(MotionField, MotionValue); 8] = [
            (Volume, 1.5.into()),
            (Fade, f64::NAN.into()),
            (Camera, "yes".into()),
            (Folder, "..\\x".into()),
            (Folder, "..".into()),
            (SkirtBones, "skirt,, coat".into()),
            (SkirtBones, "_".into()),
            (PlayKey, "f6\nx=1".into()),
        ];
        for (field, value) in refused {
            assert!(write(root, &[(field, Some(value.clone()))], NEW).is_err(), "{field:?} {value:?}");
        }
        // Two actions on one key.
        write(root, &[(PlayKey, Some("f6".into()))], NEW).unwrap();
        assert!(write(root, &[(NextKey, Some("f6".into()))], NEW).is_err());
        assert_eq!(read(root, NEW).unwrap().key_owner(NextKey, "f6"), Some(PlayKey));
        fs::write(root.join(FILE), "[motion]\nplace_left=f7\nplace1=0.5,0,0,0\n").unwrap();
        assert!(write(root, &[(NextKey, Some("f7".into()))], NEW).is_err());
        // Older ones drop the file for an entry they do not know, or know no such file.
        let older = Some("1.1.0.390");
        assert!(write(root, &[(Skirt, Some(false.into()))], older).is_err());
        assert!(read(root, older).is_some_and(|settings| settings.has(Camera) && !settings.has(Skirt)));
        assert!(read(root, Some("1.1.0.365")).is_none() && read(root, None).is_none());
    }

    #[test]
    fn who_dances_and_the_keys_of_the_stage_come_with_their_versions() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let places = "[motion]\nplace=0.000,0.000,1.500,180.0\nplace2=-0.400,0.000,0.000,0.0\n";
        fs::write(root.join(FILE), places).unwrap();
        let has = |version: &str| {
            let settings = read(root, Some(version)).unwrap();
            [PlaceGround, StandIns, Partners, PlaceLeftKey, DragKey].map(|field| settings.has(field))
        };
        assert_eq!(has("1.1.0.416"), [false; 5]);
        assert_eq!(has("1.1.0.417"), [true, false, false, true, false]);
        assert_eq!(has("1.1.0.420"), [true; 5]);
        assert!(read(root, NEW).unwrap().partners().is_empty());
        let new = Some("1.1.0.435");
        write(root, &[(Partners, Some("chr_0005_chen, chr_0004_pelica".into())), (DragKey, Some("xbutton1".into()))], new).unwrap();
        // EFMR keeps the places in the same file.
        let text = fs::read_to_string(root.join(FILE)).unwrap();
        assert_eq!(text, format!("{places}cast=chr_0005_chen, chr_0004_pelica\ndrag=xbutton1\n"));
        let settings = read(root, new).unwrap();
        assert_eq!((settings.partners(), settings.key_owner(PlayKey, "xbutton1")), (vec!["chr_0005_chen", "chr_0004_pelica"], Some(DragKey)));
        for wrong in ["", "chr_0005_chen,", "陈千语", "a,b,c,d,e,f,g,h"] {
            assert!(write(root, &[(Partners, Some(wrong.into()))], new).is_err(), "{wrong}");
        }
        write(root, &[(Partners, None)], new).unwrap();
        assert!(!fs::read_to_string(root.join(FILE)).unwrap().contains("cast"));
    }

    #[test]
    fn a_broken_file_is_named_with_its_line_and_stays() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        for (text, line) in [
            ("[motion]\nvolume=2\n", 2),
            ("[motion]\nloop=on\nloop=off\n", 3),
            ("[motion]\nplay=f6\nnext=f6\n", 3),
            ("volume=1\n", 1),
            ("[motion]\n\nwhat\n", 3),
        ] {
            fs::write(root.join(FILE), text).unwrap();
            let fault = read(root, NEW).unwrap().fault.unwrap();
            assert_eq!(fault.line, Some(line), "{text}");
            assert!(fault.to_string().contains(FILE) && fault.to_string().contains(&line.to_string()));
            assert!(write(root, &[(Camera, Some(false.into()))], NEW).is_err());
            assert_eq!(fs::read_to_string(root.join(FILE)).unwrap(), text);
        }
    }

    #[test]
    fn the_works_are_in_the_folder_the_file_names() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        assert_eq!(folder(root), root.join("Motions"));
        fs::write(root.join(FILE), "[motion]\nfolder=Dances\n").unwrap();
        fs::create_dir_all(root.join("Dances/a")).unwrap();
        fs::write(root.join("Dances/a/dance.efmotion"), b"").unwrap();
        let found = works(root);
        assert_eq!((found.folder, found.sets.len(), found.sets[0].actors), (root.join("Dances"), 1, 1));
    }
}
