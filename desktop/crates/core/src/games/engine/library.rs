//! Which Mod a script of the engine belongs to.

use crate::{
    characters::shelves::{self, Item},
    games::definitions::DISABLED_PREFIX,
    prelude::*,
};

/// A Mod in the library, as its pages call it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModName {
    pub character: String,
    /// Empty for a script beside the Mods of an item.
    pub mod_name: String,
}

impl ModName {
    pub fn title(&self) -> String {
        if self.mod_name.is_empty() { self.character.clone() } else { format!("{} / {}", self.character, self.mod_name) }
    }
}

/// The items of a library, read once for many scripts.
pub struct Library {
    root: PathBuf,
    items: Vec<(String, Item)>,
}

impl Library {
    /// `root` is the engine's folder, which has the Mods below it.
    pub fn new(root: &Path) -> Self {
        let items = shelves::items(&root.join("Mods")).unwrap_or_default();
        Self { root: root.to_path_buf(), items: items.into_iter().map(|item| (paths::comparable(&item.root), item)).collect() }
    }

    /// `script` is relative to the engine's folder. Nothing for the importer's own.
    pub fn mod_of(&self, script: &str) -> Option<ModName> {
        let file = paths::resolve(self.root.join(script));
        let lower = paths::comparable(&file);
        let inside = |known: &str| lower.strip_prefix(known).is_some_and(|rest| rest.starts_with('\\'));
        let (_, item) = self.items.iter().find(|(known, _)| inside(known))?;
        let mut below = file.components().skip(paths::resolve(&item.root).components().count());
        let first = below.next().map(|level| level.as_os_str().to_string_lossy().into_owned()).unwrap_or_default();
        let folder = below.next().map(|_| first).unwrap_or_default();
        let mod_name = folder.strip_prefix(DISABLED_PREFIX).unwrap_or(&folder).to_owned();
        Some(ModName { character: item.name.clone(), mod_name })
    }

    /// The title of its Mod, or the script itself. One that is gone goes by its last folders.
    pub fn title(&self, script: &str) -> String {
        if let Some(name) = self.mod_of(script) {
            return name.title();
        }
        let levels: Vec<&str> = script.split(['\\', '/']).filter(|level| !level.is_empty()).collect();
        match levels[..] {
            [library, .., item, folder, _] if library.eq_ignore_ascii_case("mods") => format!("{item} / {folder}"),
            _ => script.to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::test_files::write;

    #[test]
    fn a_script_belongs_to_the_folder_below_its_item() {
        let folder = tempfile::tempdir().unwrap();
        write(folder.path(), "Mods/长离/Red Coat/parts/body.ini", "");
        write(folder.path(), "Mods/长离/mod.ini", "");
        let library = Library::new(folder.path());
        assert_eq!(library.title(r"Mods\长离\Red Coat\parts\body.ini"), "长离 / Red Coat");
        assert_eq!(library.title(r"mods\长离\red coat\x.ini"), "长离 / red coat");
        assert_eq!(library.title(r"Mods\长离\mod.ini"), "长离");
        assert_eq!(library.mod_of(r"Core\WWMI\main.ini"), None);
        assert_eq!(library.title("d3dx.ini"), "d3dx.ini");
        assert_eq!(library.title(r"Mods\角色\gone\Old Coat\mod.ini"), "gone / Old Coat");
    }
}
