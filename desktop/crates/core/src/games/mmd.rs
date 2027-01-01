//! Folders with movements of MikuMikuDance, music and a camera, which SPF and EFMR play. A running game lists them itself;
//! this looks into the folder without it.

use std::{
    fs::{self, File},
    io::Read,
};

use super::{
    ini_file::{Ini, Wins},
    pak::spf::dialect,
};
use crate::{prelude::*, support::js};

const SETTINGS: &str = "set.ini";
const MUSIC: [&str; 8] = ["wav", "mp3", "flac", "ogg", "m4a", "aac", "wma", "opus"];
/// A folder of folders is no work, and nobody has more.
const MOST: usize = 500;

/// A folder with movements, music and a camera.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MotionSet {
    pub index: u32,
    /// The name of its folder.
    pub id: String,
    pub name: String,
    /// How many characters it moves.
    #[serde(alias = "dancers")]
    pub actors: u32,
    pub camera: bool,
    pub music: bool,
    pub seconds: Option<f64>,
    /// How many times its author had a hand touch something.
    pub contacts: u32,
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

/// Where the stage or a dancer was put: metres to the right, up and forward, and degrees to the right.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Spot {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub turn: f64,
}

impl Spot {
    /// How far somebody can be put aside, and up or down.
    pub const REACH: f64 = 5.;
    pub const HEIGHT: f64 = 2.;

    /// Right, up, forward and the turn, with what is within reach.
    pub(super) fn within(self) -> [f64; 4] {
        // The sum turns a negative zero into the plain one.
        let within = |value: f64, most: f64| (value.clamp(-most, most) * 1000.).round() / 1000. + 0.;
        [within(self.x, Self::REACH), within(self.y, Self::HEIGHT), within(self.z, Self::REACH), within(self.turn, 360.)]
    }

    /// What a runtime is asked for after `motion`. Without a spot the dancer, or the stage as 0, goes back.
    pub(super) fn command(dancer: u32, spot: Option<Self>) -> Vec<String> {
        let place = spot.map_or_else(|| vec!["reset".to_owned()], |spot| spot.within().map(js::number).into());
        ["place".to_owned(), dancer.to_string()].into_iter().chain(place).collect()
    }
}

/// The stage, dancer 0, or a dancer who was put elsewhere.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Placed {
    pub dancer: u32,
    #[serde(flatten)]
    pub spot: Spot,
}

/// Who reads the folder.
#[derive(Clone, Copy, Debug)]
pub(super) struct Reader {
    /// The ending of movements that were fitted to the characters beforehand. Their names tell what is in them.
    pub converted: Option<&'static str>,
    /// The group of its texts.
    pub texts: &'static str,
}

pub(super) enum Movement {
    Body,
    Camera,
    /// Expressions alone, or nothing.
    Other,
}

/// By the first bytes: the name of the model, which is a fixed one for cameras, and the number of bone frames.
pub(super) fn movement(file: &Path) -> Option<Movement> {
    const START: &[u8] = b"Vocaloid Motion Data";
    /// 「カメラ・照明」 in Shift-JIS.
    const CAMERA: &[u8] = b"\x83\x4a\x83\x81\x83\x89";
    let mut head = [0; 54];
    File::open(file).ok()?.read_exact(&mut head).ok()?;
    if !head.starts_with(START) {
        return None;
    }
    Some(match &head[30..] {
        [start @ .., a, b, c, d] if u32::from_le_bytes([*a, *b, *c, *d]) > 0 && !start.starts_with(CAMERA) => Movement::Body,
        name if name.starts_with(CAMERA) => Movement::Camera,
        _ => Movement::Other,
    })
}

/// By the name of the file.
fn named(file: &Path) -> Movement {
    let name = file.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| name.contains(word));
    if has(&["camera", "cam_", "_cam", "カメラ", "镜头", "鏡頭", "相机"]) {
        Movement::Camera
    } else if has(&["face", "facial", "morph", "lip", "表情", "リップ", "口型"]) {
        Movement::Other
    } else {
        Movement::Body
    }
}

impl Reader {
    fn work(self, folder: &Path) -> Option<MotionSet> {
        let text = |key: &str| format!("{}.{key}", self.texts);
        let files: Vec<PathBuf> = fs::read_dir(folder).ok()?.flatten().map(|entry| entry.path()).collect();
        let kind = |file: &Path| file.extension().map(|kind| kind.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        let is_converted = |file: &Path| self.converted.is_some_and(|converted| kind(file) == converted);
        let movements: Vec<_> = files.iter().filter(|file| kind(file) == "vmd" || is_converted(file)).collect();
        let own = Ini::read(&folder.join(SETTINGS), dialect(Wins::Last)).ok().flatten();
        if movements.is_empty() && own.is_none() {
            return None;
        }
        let name = own.as_ref().and_then(|ini| {
            let mut entries = ini.sections().into_iter().flat_map(|(_, entries)| entries);
            entries.find(|entry| entry.key.eq_ignore_ascii_case("name")).map(|entry| entry.value.to_owned())
        });
        let id = folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let mut set = MotionSet {
            name: name.filter(|name| !name.is_empty()).unwrap_or_else(|| id.clone()),
            id,
            music: files.iter().any(|file| MUSIC.contains(&kind(file).as_str())),
            ..Default::default()
        };
        for file in movements {
            match if is_converted(file) { Some(named(file)) } else { movement(file) } {
                Some(Movement::Body) => set.actors += 1,
                Some(Movement::Camera) => set.camera = true,
                Some(Movement::Other) => {}
                None => set.error = Some(t!(text("unreadable"), file = file.file_name().unwrap_or_default().to_string_lossy())),
            }
        }
        if set.actors == 0 && !set.camera && set.error.is_none() && own.is_none() {
            set.error = Some(t!(text("empty")));
        }
        Some(set)
    }

    /// The works as the folder has them, by name.
    pub fn works(self, folder: &Path) -> MotionSets {
        let is_on = |name: &str| !name.starts_with("DISABLED");
        let entries = fs::read_dir(folder).into_iter().flatten().flatten();
        let entries = entries.filter(|entry| entry.path().is_dir() && is_on(&entry.file_name().to_string_lossy()));
        let mut folders: Vec<PathBuf> = entries.map(|entry| entry.path()).take(MOST).collect();
        folders.sort_by_key(|folder| folder.file_name().map(|name| name.to_string_lossy().to_lowercase()));
        let mut sets: Vec<_> = folders.iter().filter_map(|folder| self.work(folder)).collect();
        sets.iter_mut().zip(0..).for_each(|(set, index)| set.index = index);
        MotionSets { folder: folder.to_path_buf(), scanning: false, sets }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPF: Reader = Reader { converted: None, texts: "desktop.spf.motion" };
    const EFMR: Reader = Reader { converted: Some("efmotion"), texts: "desktop.efmr.motion" };

    fn vmd(name: &[u8], frames: u32) -> Vec<u8> {
        let mut bytes = b"Vocaloid Motion Data 0002\0\0\0\0\0".to_vec();
        bytes.extend(name);
        bytes.resize(50, 0);
        bytes.extend(frames.to_le_bytes());
        bytes.extend([0; 200]);
        bytes
    }

    #[test]
    fn a_work_is_a_folder_with_movements() {
        let folder = tempfile::tempdir().unwrap();
        let write = |name: &str, bytes: &[u8]| {
            let file = folder.path().join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, bytes).unwrap();
        };
        write("b/dance.vmd", &vmd(b"Miku", 900));
        write("b/second.VMD", &vmd(b"Luka", 900));
        write("b/face.vmd", &vmd(b"Miku", 0));
        write("b/camera.vmd", &vmd("カメラ・照明".as_bytes(), 0));
        write("b/song.MP3", b"");
        write("A/one.vmd", b"no movement");
        write("A/set.ini", "[set]\nname=极乐净土\n".as_bytes());
        write("pictures/x.png", b"");
        write("DISABLED_c/dance.vmd", &vmd(b"Miku", 900));
        write("d/dance.efmotion", b"");
        write("d/dance_camera.efmotion", b"");
        write("d/口型.efmotion", b"");
        // The real name of a camera is Shift-JIS.
        write("b/camera.vmd", &vmd(b"\x83\x4a\x83\x81\x83\x89\x81\x45\x8f\xc6\x96\xbe", 0));
        let found = SPF.works(folder.path());
        let names: Vec<_> = found.sets.iter().map(|set| (set.index, set.name.as_str())).collect();
        assert_eq!(names, [(0, "极乐净土"), (1, "b")]);
        assert_eq!((found.sets[1].actors, found.sets[1].camera, found.sets[1].music), (2, true, true));
        assert!(found.sets[0].error.as_ref().unwrap().contains("one.vmd") && found.sets[1].error.is_none());
        assert!(SPF.works(&folder.path().join("none")).sets.is_empty());
        let converted = EFMR.works(folder.path()).sets.pop().unwrap();
        assert_eq!((converted.name.as_str(), converted.actors, converted.camera, converted.error), ("d", 1, true, None));
    }
}
