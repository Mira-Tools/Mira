//! What the folders EFMR reports are called in the library: whose Mod it is, its name, and the part of it.

use crate::{characters::shelves, prelude::*};

/// The place of a folder with scripts.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct ModName {
    /// The character or what else the Mod is for. Empty for a script that lies in the library by itself.
    pub item: String,
    pub name: String,
    /// The folder inside of the Mod, for one of several. Usually empty.
    pub part: String,
}

/// The library as it was when this was made.
#[derive(Clone, Debug, Default)]
pub struct ModNames {
    sorted: bool,
    /// Where the items are, relative to the library in lower case, and their names.
    items: Vec<(String, String)>,
}

impl ModNames {
    /// `root` is EFMR's folder.
    pub fn new(root: &Path) -> Self {
        let library = root.join("Mods");
        let place = |path: &Path| path.strip_prefix(&library).unwrap_or(path).to_string_lossy().to_lowercase();
        let items = shelves::items(&library).unwrap_or_default();
        Self { sorted: shelves::is_sorted(&library), items: items.into_iter().map(|item| (place(&item.root), item.name)).collect() }
    }

    /// Nothing for a folder outside of the library, which belongs to EFMR itself.
    pub fn of(&self, path: &str) -> Option<ModName> {
        let levels: Vec<&str> = path.split(['\\', '/']).filter(|level| !level.is_empty()).collect();
        let (first, levels) = levels.split_first()?;
        if !first.eq_ignore_ascii_case("mods") {
            return None;
        }
        let depth = shelves::mod_depth(levels, self.sorted);
        if levels.len() < depth {
            // A script without a place, or an item that is one Mod itself.
            let (name, above) = levels.split_last()?;
            return Some(ModName { item: above.last().map(|item| (*item).to_owned()).unwrap_or_default(), name: (*name).to_owned(), part: String::new() });
        }
        let place = levels[..depth - 1].join("\\").to_lowercase();
        let known = self.items.iter().find(|(known, _)| *known == place).map(|(_, name)| name.clone());
        Some(ModName {
            item: known.unwrap_or_else(|| levels[depth - 2].to_owned()),
            name: levels[depth - 1].to_owned(),
            part: levels[depth..].join(" / "),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_are_named_as_the_library_does() {
        let folder = tempfile::tempdir().unwrap();
        for path in ["Mods/角色/黎风/Red Coat/Shoes", "Mods/_武器_/剑/宏愿/Ink"] {
            std::fs::create_dir_all(folder.path().join(path)).unwrap();
        }
        let named = |names: &ModNames, path: &str| names.of(path).map(|name| [name.item, name.name, name.part].join("|"));
        let flat = ModNames { sorted: false, items: Vec::new() };
        assert_eq!(named(&flat, "Mods\\黎风\\Red Coat").as_deref(), Some("黎风|Red Coat|"));
        std::fs::write(folder.path().join("Mods/.qaqr-layout.json"), r#"{"version":3}"#).unwrap();
        let names = ModNames::new(folder.path());
        for (path, expected) in [
            ("Mods\\角色\\黎风\\Red Coat", Some("黎风|Red Coat|")),
            ("Mods\\角色\\黎风\\Red Coat\\Shoes\\High", Some("黎风|Red Coat|Shoes / High")),
            ("mods/_武器_/剑/宏愿/Ink", Some("宏愿|Ink|")),
            ("Mods\\gone\\who\\Coat", Some("who|Coat|")),
            ("Mods\\alone.ini", Some("|alone.ini|")),
            ("Core\\EFMI", None),
        ] {
            assert_eq!(named(&names, path).as_deref(), expected, "{path}");
        }
    }
}
