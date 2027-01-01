//! What a build of the engine can do, told by the files it names. The version cannot: builds of the original authors
//! have the same numbers, and the add-on for Direct3D 12 counts on its own.

use std::{
    collections::HashMap,
    fs,
    sync::{Mutex, PoisonError},
    time::SystemTime,
};

use memchr::memmem;

use super::{
    Backend,
    settings::{EngineField, EngineFile},
};
use crate::{install::mi_forks::contains_wide, prelude::*};

/// Nothing of it is there in a build from before the features, and in the original ones.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Support {
    /// The control channel, `mira-options.ini` and `mira-binds.ini`.
    pub control: bool,
    pub matches: bool,
    pub camera: bool,
    pub motion: bool,
    /// Dancers can be put elsewhere and pulled with the mouse. An older build refuses a file with the entries for it.
    pub places: bool,
    /// Performances have a pace, longer steps and hair that swings, and expressions are guessed. Refused before as well.
    pub pace: bool,
    /// The free camera takes the input from the game, sways and keeps characters whole. Refused before as well.
    pub flight: bool,
    /// `mira-display.ini`, on Direct3D 11.
    pub display: bool,
    /// It has the width of outlines, on Direct3D 11.
    pub outlines: bool,
    /// `mira-video.ini`, on Direct3D 11.
    pub memory: bool,
    /// It can have the missing levels of textures made, on Direct3D 11.
    pub mips: bool,
    /// Sounds and videos of Mods.
    pub media: bool,
    /// What the game itself shows, `mira-game.ini`.
    pub game: bool,
    /// Others can stand beside the player's character.
    pub guests: bool,
    /// What the engine, each Mod and each script cost.
    pub perf: bool,
    /// The entries of its own file the add-on for Direct3D 12 knows, which grew over its versions: a bit for each by its
    /// place in [`addon_fields`].
    addon: u64,
}

impl Support {
    pub fn is_empty(self) -> bool {
        self == Self::default()
    }

    /// Whether the build does something for a setting.
    pub fn takes(self, field: EngineField, backend: Backend) -> bool {
        use EngineFile::*;
        match field.file(backend) {
            None => false,
            Some(Display) => self.display && (self.outlines || field != EngineField::OutlineWidth),
            Some(Stage) if field.needs_places() => self.places,
            Some(Stage) if field.needs_pace() => self.pace,
            Some(Stage) => self.motion,
            Some(Match) => self.matches,
            Some(Options) => self.control,
            Some(Video) => self.memory && (self.mips || field != EngineField::AllMips),
            Some(Media) => self.media,
            Some(Game) => self.game && (self.guests || !field.needs_guests()),
            Some(Addon) => addon_fields().position(|(known, _)| known == field).is_some_and(|place| self.addon >> place & 1 == 1),
        }
    }
}

/// The settings that the add-on for Direct3D 12 has in its own file, with their names there.
fn addon_fields() -> impl Iterator<Item = (EngineField, &'static str)> {
    EngineField::ALL.iter().filter_map(|field| Some((*field, field.addon_key()?)))
}

fn addon_entries(bytes: &[u8]) -> u64 {
    let named = addon_fields().enumerate().filter(|(_, (_, key))| contains_wide(bytes, key));
    named.map(|(place, _)| 1 << place).sum()
}

pub(super) fn of(bytes: &[u8]) -> Support {
    let names = |word: &[u8]| memmem::find(bytes, word).is_some();
    Support {
        control: contains_wide(bytes, "XXMI.Control."),
        matches: contains_wide(bytes, "mira-match.ini"),
        camera: contains_wide(bytes, "mira-camera.ini"),
        // The add-on names `mira-stage.ini` for its camera long before it can play anything.
        motion: names(b"mira-rigs"),
        places: names(b"place_turn_left"),
        pace: names(b"guess_faces"),
        flight: names(b"take_input"),
        display: contains_wide(bytes, "mira-display.ini"),
        outlines: names(b"outline_width"),
        memory: contains_wide(bytes, "mira-video.ini"),
        // Of its line in the log.
        mips: names(b"mip chains"),
        media: contains_wide(bytes, "mira-media.ini"),
        // The file came with the way to the game's objects, and what can be done with them later.
        game: contains_wide(bytes, "mira-game.ini") && names(b"missing_pack"),
        // Of how somebody is who cannot come.
        guests: names(b"not_a_person"),
        perf: names(b"hitches"),
        addon: addon_entries(bytes),
    }
}

/// Reads a program once for as long as it stays the same.
pub(super) fn of_file(file: &Path) -> Support {
    type Known = HashMap<PathBuf, (u64, SystemTime, Support)>;
    static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
    let Ok(data) = fs::metadata(file) else { return Support::default() };
    let stamp = (data.len(), data.modified().unwrap_or(SystemTime::UNIX_EPOCH));
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let known = known.get_or_insert_default();
    if let Some((size, modified, support)) = known.get(file)
        && (*size, *modified) == stamp
    {
        return *support;
    }
    let support = fs::read(file).map(|bytes| of(&bytes)).unwrap_or_default();
    known.insert(file.to_owned(), (stamp.0, stamp.1, support));
    support
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_build_can_do_what_it_names_a_file_for() {
        let wide = |text: &str| text.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        let build = [wide(r"\\.\pipe\XXMI.Control."), wide("mira-camera.ini"), wide("mira-stage.ini")].concat();
        assert_eq!(of(&build), Support { control: true, camera: true, ..Default::default() });
        assert!(of(&[build, b"mira-rigs".to_vec()].concat()).motion);
        // What a file got later is told apart from the file.
        let older = of(&[wide("mira-display.ini"), wide("mira-video.ini"), b"mira-rigs".to_vec()].concat());
        let newer = Support { pace: true, outlines: true, mips: true, ..older };
        let later = [EngineField::Speed, EngineField::OutlineWidth, EngineField::AllMips];
        assert_eq!(later.map(|field| older.takes(field, Backend::Dx11)), [false; 3]);
        assert_eq!(later.map(|field| newer.takes(field, Backend::Dx11)), [true; 3]);
        assert!(older.takes(EngineField::HideUid, Backend::Dx11) && older.takes(EngineField::Cloth, Backend::Dx11));
        let of_game = Support { game: true, ..Default::default() };
        let guests = |support: Support| [EngineField::Bloom, EngineField::Formation].map(|field| support.takes(field, Backend::Dx12));
        assert_eq!((guests(of_game), guests(Support { guests: true, ..of_game })), ([true, false], [true, true]));
        assert!(addon_fields().count() <= u64::BITS as usize);
        // The author's add-on got its entries one after the other.
        let addon = of(&[wide("hide_uid"), wide("tex_background")].concat());
        let takes = [EngineField::HideUid, EngineField::LoadBehind, EngineField::CharacterLights, EngineField::HudKey, EngineField::Volume];
        assert_eq!(takes.map(|field| addon.takes(field, Backend::Dx12)), [true, true, false, false, false]);
        assert!(!addon.takes(EngineField::HideUid, Backend::Dx11));
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("d3d11.dll");
        assert!(of_file(&file).is_empty());
        fs::write(&file, wide("mira-match.ini")).unwrap();
        assert!(of_file(&file).matches && !of_file(&file).control);
        fs::write(&file, "3DMigoto").unwrap();
        assert!(of_file(&file).is_empty());
    }
}
