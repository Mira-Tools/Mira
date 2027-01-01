//! The works SPF can play, `native/spf/docs/motion.md`: folders with movements of MikuMikuDance, music and a camera.
//! The running game lists them itself; this looks into the folder without it.

use std::{fs::{self, File}, io::Read};

use super::{
    ini::{Ini, Wins},
    pipe::{MotionSet, MotionSets},
    settings::{SpfField, SpfSettings},
};
use crate::prelude::*;

const SETTINGS: &str = "set.ini";
const MUSIC: [&str; 8] = ["wav", "mp3", "flac", "ogg", "m4a", "aac", "wma", "opus"];
/// A folder of folders is no work, and nobody has more.
const MOST: usize = 500;

/// The folder with the works, wherever the player put it.
pub fn folder(root: &Path, settings: &SpfSettings) -> PathBuf {
    let own = settings.word(SpfField::MotionFolder);
    match own.trim() {
        "" => root.parent().unwrap_or(root).join("MMD"),
        own if Path::new(own).is_absolute() => own.into(),
        own => root.join(own),
    }
}

enum Movement {
    Body,
    Camera,
    /// Expressions alone, or nothing.
    Other,
}

/// By the first bytes: the name of the model, which is a fixed one for cameras, and the number of bone frames.
fn movement(file: &Path) -> Option<Movement> {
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

fn work(folder: &Path) -> Option<MotionSet> {
    let files: Vec<PathBuf> = fs::read_dir(folder).ok()?.flatten().map(|entry| entry.path()).collect();
    let kind = |file: &Path| file.extension().map(|kind| kind.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let movements: Vec<_> = files.iter().filter(|file| kind(file) == "vmd").collect();
    let own = Ini::read(&folder.join(SETTINGS), Wins::Last).ok().flatten();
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
        match movement(file) {
            Some(Movement::Body) => set.actors += 1,
            Some(Movement::Camera) => set.camera = true,
            Some(Movement::Other) => {}
            None => set.error = Some(t!("desktop.spf.motion.unreadable", file = file.file_name().unwrap_or_default().to_string_lossy())),
        }
    }
    if set.actors == 0 && !set.camera && set.error.is_none() && own.is_none() {
        set.error = Some(t!("desktop.spf.motion.empty"));
    }
    Some(set)
}

/// The works as the folder has them, by name.
pub fn works(folder: &Path) -> MotionSets {
    let is_on = |name: &str| !name.starts_with("DISABLED");
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let entries = entries.filter(|entry| entry.path().is_dir() && is_on(&entry.file_name().to_string_lossy()));
    let mut folders: Vec<PathBuf> = entries.map(|entry| entry.path()).take(MOST).collect();
    folders.sort_by_key(|folder| folder.file_name().map(|name| name.to_string_lossy().to_lowercase()));
    let mut sets: Vec<_> = folders.iter().filter_map(|folder| work(folder)).collect();
    sets.iter_mut().zip(0..).for_each(|(set, index)| set.index = index);
    MotionSets { folder: folder.to_path_buf(), scanning: false, sets }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        // The real name of a camera is Shift-JIS.
        write("b/camera.vmd", &vmd(b"\x83\x4a\x83\x81\x83\x89\x81\x45\x8f\xc6\x96\xbe", 0));
        let found = works(folder.path());
        let names: Vec<_> = found.sets.iter().map(|set| (set.index, set.name.as_str())).collect();
        assert_eq!(names, [(0, "极乐净土"), (1, "b")]);
        assert_eq!((found.sets[1].actors, found.sets[1].camera, found.sets[1].music), (2, true, true));
        assert!(found.sets[0].error.as_ref().unwrap().contains("one.vmd") && found.sets[1].error.is_none());
        assert!(works(&folder.path().join("none")).sets.is_empty());
    }

    #[test]
    fn the_folder_is_beside_the_one_of_spf_until_it_is_chosen() {
        let root = Path::new(r"D:\Mira\data\SPF");
        let folder_of = |text: &str| {
            let temporary = tempfile::tempdir().unwrap();
            fs::write(temporary.path().join("motion.ini"), text).unwrap();
            folder(root, &super::super::settings::read(temporary.path()))
        };
        assert_eq!(folder_of(""), Path::new(r"D:\Mira\data\MMD"));
        assert_eq!(folder_of("[motion]\nfolder=E:\\Dance\n"), Path::new(r"E:\Dance"));
    }
}
