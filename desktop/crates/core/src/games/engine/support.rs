//! What a build of the engine can do, told by the files it names. The version cannot: builds of the original authors
//! have the same numbers, and the add-on for Direct3D 12 counts on its own.

use std::{
    collections::HashMap,
    fs,
    sync::{Mutex, PoisonError},
    time::SystemTime,
};

use memchr::memmem;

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
    /// `mira-display.ini`, on Direct3D 11.
    pub display: bool,
    /// `mira-video.ini`, on Direct3D 11.
    pub memory: bool,
    /// Sounds and videos of Mods.
    pub media: bool,
    /// What the add-on got of its own with the key that hides the interface.
    pub addon_extras: bool,
}

impl Support {
    pub fn is_empty(self) -> bool {
        self == Self::default()
    }
}

pub(super) fn of(bytes: &[u8]) -> Support {
    Support {
        control: contains_wide(bytes, "XXMI.Control."),
        matches: contains_wide(bytes, "mira-match.ini"),
        camera: contains_wide(bytes, "mira-camera.ini"),
        // The add-on names `mira-stage.ini` for its camera long before it can play anything.
        motion: memmem::find(bytes, b"mira-rigs").is_some(),
        places: memmem::find(bytes, b"place_turn_left").is_some(),
        display: contains_wide(bytes, "mira-display.ini"),
        memory: contains_wide(bytes, "mira-video.ini"),
        media: contains_wide(bytes, "mira-media.ini"),
        addon_extras: contains_wide(bytes, "rt_textures"),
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
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("d3d11.dll");
        assert!(of_file(&file).is_empty());
        fs::write(&file, wide("mira-match.ini")).unwrap();
        assert!(of_file(&file).matches && !of_file(&file).control);
        fs::write(&file, "3DMigoto").unwrap();
        assert!(of_file(&file).is_empty());
    }
}
