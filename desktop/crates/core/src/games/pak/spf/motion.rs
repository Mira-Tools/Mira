//! The works SPF can play, `native/spf/docs/motion.md`.

use super::settings::{SpfField, SpfSettings};
use crate::{games::mmd::{MotionSets, Reader}, prelude::*};

const READER: Reader = Reader { converted: None, texts: "desktop.spf.motion" };

/// The folder with the works, wherever the player put it.
pub fn folder(root: &Path, settings: &SpfSettings) -> PathBuf {
    let own = settings.word(SpfField::MotionFolder);
    match own.trim() {
        "" => root.parent().unwrap_or(root).join("MMD"),
        own if Path::new(own).is_absolute() => own.into(),
        own => root.join(own),
    }
}

/// The works as the folder has them, by name.
pub fn works(folder: &Path) -> MotionSets {
    READER.works(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_is_beside_the_one_of_spf_until_it_is_chosen() {
        let root = Path::new(r"D:\Mira\data\SPF");
        let folder_of = |text: &str| {
            let temporary = tempfile::tempdir().unwrap();
            std::fs::write(temporary.path().join("motion.ini"), text).unwrap();
            folder(root, &super::super::settings::read(temporary.path()))
        };
        assert_eq!(folder_of(""), Path::new(r"D:\Mira\data\MMD"));
        assert_eq!(folder_of("[motion]\nfolder=E:\\Dance\n"), Path::new(r"E:\Dance"));
    }
}
