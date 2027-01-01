//! The works the engine plays, `MMD` in its folder: one folder each with motions of MikuMikuDance, music and a camera,
//! and what belongs to which in `set.ini` or in the names of the files. The rules are those of
//! `DirectX11/Mira/motion/library.cpp` of the engine.

use std::fs;

use super::{
    Engine,
    settings::{self, EngineFile, TEXTS, writing},
};
use crate::{
    games::{
        arknights::placement::safe_name,
        ini_file::{Dialect, Ini, Wins},
        mmd::{Movement, movement},
    },
    prelude::*,
    support::js,
    system::files,
};

const SETTINGS: &str = "set.ini";
const SECTION: &str = "set";
const DIALECT: Dialect = Dialect { wins: Wins::Last, trailing_comments: false, max_bytes: 16384, texts: TEXTS };
/// What the engine plays with the means of Windows.
const MUSIC: [&str; 6] = ["wav", "mp3", "m4a", "aac", "flac", "wma"];
/// Music it cannot.
const OTHER_MUSIC: [&str; 3] = ["ogg", "opus", "ape"];
const MOST_DANCERS: usize = 4;
/// The engine lists no more.
const MOST: usize = 500;
/// Seconds the music can be moved by.
const MOST_OFFSET: f64 = 3600.;
/// The engine passes over folders that begin with it, so nothing is read half copied.
const ASIDE: &str = "DISABLED_import-";

const CAMERA_WORDS: [&str; 7] = ["camera", "cam_", "_cam", "カメラ", "镜头", "鏡頭", "相机"];
const FACE_WORDS: [&str; 7] = ["face", "facial", "morph", "lip", "表情", "リップ", "口型"];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Work {
    /// The name of its folder.
    pub id: String,
    pub name: String,
    pub dancers: u32,
    pub camera: bool,
    pub music: bool,
    /// Seconds: the time in the music is that in the motion and this.
    pub offset: f64,
    /// How many times its author had a hand touch something.
    pub contacts: u32,
    /// Why the engine leaves it out or cannot play it.
    pub error: Option<String>,
}

/// The folder with the works. The settings can name another one beside it.
pub fn folder(engine: &Engine) -> PathBuf {
    let own = Ini::read(&engine.root.join(EngineFile::Stage.name()), DIALECT).ok().flatten();
    let own = own.as_ref().and_then(|ini| ini.get("stage", "folder")).filter(|name| is_plain(name));
    engine.root.join(own.unwrap_or("MMD"))
}

/// A single level of a path.
fn is_plain(name: &str) -> bool {
    !name.is_empty() && !matches!(name, "." | "..") && !name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
}

fn kind_of(file: &Path) -> String {
    file.extension().map(|kind| kind.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

fn name_of(file: &Path) -> String {
    file.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// The files of a folder by name, without what lies deeper.
fn files_in(folder: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let plain = entries.filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()));
    let mut files: Vec<PathBuf> = plain.map(|entry| entry.path()).collect();
    files.sort();
    files
}

/// Which file of a work is what.
#[derive(Clone, Debug, Default, PartialEq)]
struct Parts {
    motions: Vec<String>,
    faces: Vec<String>,
    camera: Option<String>,
    music: Option<String>,
}

/// Without `set.ini` the names of the files decide.
fn guess(folder: &Path) -> Parts {
    let mut parts = Parts::default();
    for file in files_in(folder) {
        let stem = file.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
        let has = |words: &[&str]| words.iter().any(|word| stem.contains(word));
        let name = name_of(&file);
        match kind_of(&file).as_str() {
            "vmd" if has(&CAMERA_WORDS) => drop(parts.camera.get_or_insert(name)),
            "vmd" if has(&FACE_WORDS) => parts.faces.extend((parts.faces.len() < MOST_DANCERS).then_some(name)),
            "vmd" => parts.motions.extend((parts.motions.len() < MOST_DANCERS).then_some(name)),
            kind if MUSIC.contains(&kind) => drop(parts.music.get_or_insert(name)),
            _ => {}
        }
    }
    parts
}

fn numbered(stem: &str, index: usize) -> String {
    if index == 0 { stem.to_owned() } else { format!("{stem}{}", index + 1) }
}

fn from_settings(ini: &Ini) -> Parts {
    let get = |key: &str| ini.get(SECTION, key).filter(|value| !value.is_empty()).map(str::to_owned);
    let list = |stem: &str| (0..MOST_DANCERS).map_while(|index| get(&numbered(stem, index))).collect::<Vec<_>>();
    Parts { motions: list("motion"), faces: list("face"), camera: get("camera"), music: get("music") }
}

impl Parts {
    fn files(&self) -> impl Iterator<Item = &String> {
        self.motions.iter().chain(&self.faces).chain(&self.camera).chain(&self.music)
    }

    /// Why the engine would not play it.
    fn problem(&self, folder: &Path) -> Option<String> {
        if let Some(missing) = self.files().find(|name| !is_plain(name) || !folder.join(name).is_file()) {
            return Some(t!("desktop.engine.works.missing", file = missing));
        }
        if self.motions.is_empty() && self.camera.is_none() {
            return Some(t!("desktop.engine.works.empty"));
        }
        let mut motions = self.motions.iter().chain(&self.camera);
        let broken = motions.find(|name| movement(&folder.join(name)).is_none())?;
        Some(t!("desktop.spf.motion.unreadable", file = broken))
    }
}

/// The contacts of hands the engine can use, as far as the file alone tells.
fn contacts(ini: &Ini) -> u32 {
    let is_one = |(name, _): &(&str, _)| {
        let has = |key: &str, wanted: fn(&str) -> bool| ini.get(name, key).is_some_and(wanted);
        name.to_lowercase().starts_with("contact") && has("hand", |hand| matches!(hand, "left" | "right")) && has("to", |to| !to.is_empty())
    };
    ini.sections().iter().filter(|section| is_one(section)).count() as u32
}

fn work(folder: &Path) -> Option<Work> {
    let id = name_of(folder);
    let mut work = Work { name: id.clone(), id, ..Default::default() };
    let own = match Ini::read(&folder.join(SETTINGS), DIALECT) {
        Ok(own) => own,
        Err(error) => return Some(Work { error: Some(error.to_string()), ..work }),
    };
    let parts = own.as_ref().map_or_else(|| guess(folder), from_settings);
    if own.is_none() && parts == Parts::default() {
        return None;
    }
    if let Some(ini) = &own {
        work.name = ini.get(SECTION, "name").filter(|name| !name.is_empty()).unwrap_or(&work.name).to_owned();
        if let Some(offset) = ini.get(SECTION, "audio_offset") {
            let seconds = offset.parse::<f64>().ok().filter(|offset| offset.abs() <= MOST_OFFSET);
            work.offset = seconds.unwrap_or_default();
            work.error = seconds.is_none().then(|| t!("desktop.engine.works.offsetWrong", text = offset));
        }
    }
    work.contacts = own.as_ref().map_or(0, contacts);
    work.dancers = parts.motions.len() as u32;
    (work.camera, work.music) = (parts.camera.is_some(), parts.music.is_some());
    work.error = work.error.or_else(|| parts.problem(folder));
    Some(work)
}

/// The works as their folder has them, by name.
pub fn works(folder: &Path) -> Vec<Work> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let on = entries.filter(|entry| entry.path().is_dir() && !entry.file_name().to_string_lossy().starts_with("DISABLED"));
    let mut folders: Vec<PathBuf> = on.map(|entry| entry.path()).take(MOST).collect();
    folders.sort_by(|left, right| crate::support::collate::compare_numeric(&name_of(left), &name_of(right)));
    folders.iter().filter_map(|folder| work(folder)).collect()
}

/// A folder of the library that is there.
fn place(folder: &Path, id: &str) -> Result<PathBuf> {
    let place = folder.join(id);
    ensure!(is_plain(id) && place.is_dir(), t!("desktop.engine.works.gone"));
    Ok(place)
}

/// Changes an entry of `set.ini`. Once there is one the names of the files count for nothing, so a new one says what
/// they said.
fn set(place: &Path, key: &str, value: &str) -> Result<()> {
    let _writing = writing();
    let file = place.join(SETTINGS);
    let mut ini = match Ini::read(&file, DIALECT)? {
        Some(ini) => ini,
        None => {
            let (mut ini, parts) = (Ini::new(DIALECT), guess(place));
            ini.set(SECTION, "name", &name_of(place));
            for (stem, names) in [("motion", &parts.motions), ("face", &parts.faces)] {
                names.iter().enumerate().for_each(|(index, name)| ini.set(SECTION, &numbered(stem, index), name));
            }
            for (key, name) in [("camera", &parts.camera), ("music", &parts.music)] {
                if let Some(name) = name {
                    ini.set(SECTION, key, name);
                }
            }
            ini
        }
    };
    ini.set(SECTION, key, value);
    ini.write(&file)
}

pub(crate) fn rename(folder: &Path, id: &str, name: &str) -> Result<()> {
    let name = name.trim();
    ensure!(!name.is_empty() && name.chars().count() <= 80 && !name.contains(['\r', '\n']), t!("desktop.engine.works.badName"));
    set(&place(folder, id)?, "name", name)
}

pub(crate) fn set_offset(folder: &Path, id: &str, seconds: f64) -> Result<()> {
    ensure!(seconds.abs() <= MOST_OFFSET, t!("desktop.engine.file.invalidValue"));
    set(&place(folder, id)?, "audio_offset", &js::number((seconds * 1000.).round() / 1000.))
}

pub(crate) fn remove(folder: &Path, id: &str) -> Result<()> {
    files::move_path_to_recycle_bin(place(folder, id)?, "remove a work")
}

/// What came of an import.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Imported {
    /// The names of the new folders.
    pub works: Vec<String>,
    /// Something to know about them.
    pub notes: Vec<String>,
}

fn is_part(file: &Path) -> bool {
    let kind = kind_of(file);
    kind == "vmd" || MUSIC.contains(&kind.as_str()) || name_of(file).eq_ignore_ascii_case(SETTINGS)
}

/// A folder is a work when motions lie right in it. Otherwise the folders in it can be some.
fn sources(given: &[PathBuf]) -> Vec<(String, Vec<PathBuf>)> {
    let has_motion = |files: &[PathBuf]| files.iter().any(|file| kind_of(file) == "vmd");
    let (folders, loose): (Vec<&PathBuf>, Vec<&PathBuf>) = given.iter().partition(|path| path.is_dir());
    let mut found = Vec::new();
    for folder in folders {
        let own = files_in(folder);
        if has_motion(&own) {
            found.push((name_of(folder), own));
            continue;
        }
        let inner = fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path());
        let mut inner: Vec<PathBuf> = inner.filter(|path| path.is_dir()).collect();
        inner.sort();
        found.extend(inner.iter().map(|folder| (name_of(folder), files_in(folder))).filter(|(_, files)| has_motion(files)));
    }
    let loose: Vec<PathBuf> = loose.into_iter().cloned().collect();
    // Files that are given together belong together, and the dance names them.
    let named = loose.iter().filter(|file| kind_of(file) == "vmd").min_by_key(|file| {
        let stem = name_of(file).to_lowercase();
        CAMERA_WORDS.iter().chain(&FACE_WORDS).any(|word| stem.contains(word))
    });
    if let Some(named) = named {
        let name = named.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        found.push((name, loose));
    }
    found
}

/// Copies works into their folder. The originals stay.
pub(crate) fn import(folder: &Path, given: &[PathBuf]) -> Result<Imported> {
    let found = sources(given);
    ensure!(!found.is_empty(), t!("desktop.engine.works.nothing"));
    fs::create_dir_all(folder).with_context(|| folder.display().to_string())?;
    let mut imported = Imported::default();
    for (name, parts) in found {
        let name = safe_name(name.trim_start_matches("DISABLED").trim_start_matches('_'), "MMD");
        let free = (1..).map(|number| if number == 1 { name.clone() } else { format!("{name} ({number})") });
        let id = free.into_iter().find(|name| !folder.join(name).exists()).unwrap_or_default();
        let aside = folder.join(format!("{ASIDE}{}", uuid::Uuid::new_v4().simple()));
        let copy = || -> Result<()> {
            fs::create_dir(&aside)?;
            for file in parts.iter().filter(|file| is_part(file)) {
                fs::copy(file, aside.join(name_of(file))).with_context(|| file.display().to_string())?;
            }
            fs::rename(&aside, folder.join(&id))?;
            Ok(())
        };
        if let Err(error) = copy() {
            let _ = files::remove_path(&aside);
            return Err(error.context(t!("desktop.engine.works.copyFailed", name = name)));
        }
        let has = |kinds: &[&str]| parts.iter().any(|file| kinds.contains(&kind_of(file).as_str()));
        if has(&OTHER_MUSIC) && !has(&MUSIC) {
            imported.notes.push(t!("desktop.engine.works.otherMusic", name = id));
        }
        imported.works.push(id);
    }
    Ok(imported)
}

/// Whether a running game looks at the folder, so that it has to read it again.
pub(crate) fn are_watched(engine: &Engine) -> bool {
    settings::read(engine).is_on(settings::EngineField::Stage)
}

/// Whether a file of a work moves a body, for choosing what to import.
pub fn is_movement(file: &Path) -> bool {
    matches!(movement(file), Some(Movement::Body | Movement::Camera))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vmd(model: &[u8], frames: u32) -> Vec<u8> {
        let mut bytes = b"Vocaloid Motion Data 0002\0\0\0\0\0".to_vec();
        bytes.extend(model);
        bytes.resize(50, 0);
        bytes.extend(frames.to_le_bytes());
        bytes.extend([0; 200]);
        bytes
    }

    fn write(folder: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let file = folder.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, bytes).unwrap();
        file
    }

    #[test]
    fn a_work_is_read_by_its_settings_or_the_names_of_its_files() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let dance = vmd(b"Miku", 900);
        for file in ["10/a.vmd", "10/b.VMD", "10/Camera.vmd", "10/表情.vmd", "2/one.vmd", "2/two.vmd", "broken/x.vmd", "DISABLED_y/x.vmd"] {
            write(root, file, if file.starts_with("broken") { b"no motion" } else { &dance });
        }
        write(root, "10/song.MP3", b"");
        write(root, "2/set.ini", "[set]\nname=极乐净土\nmotion=two.vmd\naudio_offset=-0.25\n\
            [contact palms]\ndancer=2\nhand=right\nto=1:Bip001_L_Hand\n[Contact hip]\nhand=left\nto=Bip001_Pelvis\n[contact none]\nhand=both\nto=x\n".as_bytes());
        write(root, "gone/set.ini", b"[set]\nmotion=none.vmd\n");
        write(root, "late/set.ini", b"[set]\nmotion=x.vmd\naudio_offset=1 ; s\n");
        write(root, "late/x.vmd", &dance);
        write(root, "pictures/x.png", b"");
        let works = works(root);
        // Numbers count up, as the engine sorts them.
        let shown: Vec<_> = works.iter().map(|work| (work.id.as_str(), work.dancers, work.error.is_some())).collect();
        assert_eq!(shown, [("2", 1, false), ("10", 2, false), ("broken", 1, true), ("gone", 1, true), ("late", 1, true)]);
        assert_eq!((works[0].name.as_str(), works[0].offset, works[0].music), ("极乐净土", -0.25, false));
        assert_eq!((works[0].contacts, works[1].contacts), (2, 0));
        assert!(works[1].camera && works[1].music && works[1].name == "10");
        assert!(works[3].error.as_ref().unwrap().contains("none.vmd"));
    }

    #[test]
    fn a_new_name_keeps_what_the_file_names_said() {
        let folder = tempfile::tempdir().unwrap();
        let dance = vmd(b"Miku", 900);
        for file in ["Dance/a.vmd", "Dance/b.vmd", "Dance/camera.vmd", "Dance/face.vmd"] {
            write(folder.path(), file, &dance);
        }
        write(folder.path(), "Dance/song.mp3", b"");
        let before = works(folder.path()).remove(0);
        rename(folder.path(), "Dance", " 第一支舞 ").unwrap();
        set_offset(folder.path(), "Dance", 0.123456).unwrap();
        let text = fs::read_to_string(folder.path().join("Dance/set.ini")).unwrap();
        assert_eq!(
            text,
            "[set]\r\nname=第一支舞\r\nmotion=a.vmd\r\nmotion2=b.vmd\r\nface=face.vmd\r\ncamera=camera.vmd\r\nmusic=song.mp3\r\naudio_offset=0.123\r\n"
        );
        let after = works(folder.path()).remove(0);
        assert_eq!(after, Work { name: "第一支舞".into(), offset: 0.123, ..before });
        for id in ["..", "a/b", "none", ""] {
            assert!(rename(folder.path(), id, "x").is_err());
        }
        assert!(rename(folder.path(), "Dance", " ").is_err() && set_offset(folder.path(), "Dance", 4000.).is_err());
    }

    #[test]
    fn folders_and_loose_files_become_works_and_the_originals_stay() {
        let (from, to) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let dance = vmd(b"Miku", 900);
        for file in ["Pack/One/a.vmd", "Pack/Two/b.vmd", "Solo/dance.vmd", "loose/Camera.vmd", "loose/Waltz.vmd"] {
            write(from.path(), file, &dance);
        }
        write(from.path(), "Solo/readme.txt", b"");
        write(from.path(), "Solo/song.ogg", b"");
        write(from.path(), "loose/song.wav", b"");
        write(to.path(), "Solo/old.vmd", &dance);
        let library = to.path().join("MMD");
        let loose = ["Camera.vmd", "Waltz.vmd", "song.wav"].map(|name| from.path().join("loose").join(name));
        let given: Vec<PathBuf> = [from.path().join("Pack"), from.path().join("Solo")].into_iter().chain(loose).collect();
        let first = import(&library, &given).unwrap();
        assert_eq!(first.works, ["One", "Two", "Solo", "Waltz"]);
        assert_eq!(first.notes.len(), 1);
        let second = import(&library, &[from.path().join("Solo")]).unwrap();
        assert_eq!(second.works, ["Solo (2)"]);
        let names = |folder: &str| files_in(&library.join(folder)).iter().map(|file| name_of(file)).collect::<Vec<_>>();
        assert_eq!((names("Solo"), names("Waltz")), (vec!["dance.vmd".into()], vec!["Camera.vmd".into(), "Waltz.vmd".into(), "song.wav".into()]));
        assert!(from.path().join("Solo/song.ogg").is_file() && fs::read_dir(&library).unwrap().count() == 5);
        assert!(import(&library, &[from.path().join("Solo/readme.txt")]).is_err());
    }
}
