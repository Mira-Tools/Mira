//! Packages that lie in the game's folder without the manager: put there by hand, or by Aurora before the manager came.
//! The game loads them with every start, in whatever way the library is set.

use std::fs;

use super::{files, spf::manifest, subject};
use crate::{
    characters::{catalog, inventory::without_disabled_prefix},
    imports::{
        OTHER_CHARACTER,
        local::{self, LocalImport},
        plan::{CharacterTerms, match_character},
    },
    mods::library::{ModToggle, apply_mod_toggle},
    prelude::*,
    system::files::remove_directory_if_empty,
};

/// The folders below `Paks` that belong to Mods and not to the game.
pub(super) const MOD_FOLDERS: [&str; 4] = ["AuroraMods", "~mods", "Mods", "LogicMods"];
/// Those the manager looks for Mods in.
const SEARCHED: [&str; 2] = ["AuroraMods", "~mods"];
/// How Aurora names a folder that it shows as a group.
const GROUP: &str = "AU GRP - ";
const MAX_DEPTH: usize = 3;

/// A Mod that the manager does not know.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForeignMod {
    pub name: String,
    /// Its folder, or a file of a package that lies there alone.
    pub source: PathBuf,
    /// The folder with several Mods it is in, often a character.
    group: String,
    /// It is switched off, by its name or that of a folder above.
    off: bool,
}

/// How players and other managers mark what is switched off.
fn is_off(name: &str) -> bool {
    let name = name.to_lowercase();
    let begins = ["disabled_", "disabled-", "disabled "].iter().any(|mark| name.starts_with(mark));
    begins || name == "disabled" || name.ends_with(".disabled") || name.ends_with(".off")
}

fn folders(folder: &Path) -> Vec<(String, PathBuf)> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    // Never through a link.
    let real = entries.filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()));
    let mut found: Vec<_> = real.map(|entry| (entry.file_name().to_string_lossy().into_owned(), entry.path())).collect();
    found.sort();
    found
}

/// Every Mod that is not the manager's. `own` is the name of its folder.
pub(super) fn find(paks: &Path, own: &str) -> Vec<ForeignMod> {
    let mut found = Vec::new();
    for name in SEARCHED {
        collect(&paks.join(name), "", false, 0, own, &mut found);
    }
    found
}

fn collect(folder: &Path, group: &str, off: bool, depth: usize, own: &str, found: &mut Vec<ForeignMod>) {
    for package in files::loose_packages(folder) {
        let Some(file) = package.files.get(".pak").or_else(|| package.files.values().next()) else { continue };
        let off = off || package.off;
        let name = files::title(&package.name).to_owned();
        found.push(ForeignMod { name, source: folder.join(file), group: group.into(), off });
    }
    for (name, path) in folders(folder) {
        // What starts with an underscore belongs to SPF and to tools like it.
        if name.eq_ignore_ascii_case(own) || name.starts_with(['_', '.']) {
            continue;
        }
        let packages = files::packages(&path);
        if packages.is_empty() && !manifest::is_used_by(&path) {
            continue;
        }
        let off = off || is_off(&name) || !packages.is_empty() && packages.iter().all(|package| package.off);
        if depth < MAX_DEPTH && holds_several(&name, &path) {
            collect(&path, name.strip_prefix(GROUP).unwrap_or(&name), off, depth + 1, own, found);
        } else {
            let name = without_disabled_prefix(&name).to_owned();
            found.push(ForeignMod { name, source: path, group: group.into(), off });
        }
    }
}

/// Whether the folder is no Mod but holds some.
fn holds_several(name: &str, folder: &Path) -> bool {
    if name.starts_with(GROUP) {
        return true;
    }
    let is_mod = |(name, path): &(String, PathBuf)| {
        !["pak", "paks"].contains(&name.to_lowercase().as_str()) && files::has_packages(path)
    };
    files::loose_packages(folder).is_empty() && folders(folder).iter().filter(|folder| is_mod(folder)).count() > 1
}

/// Who the Mod is for, by its contents, the folder it was in, or its name.
fn character_of(item: &ForeignMod, game_id: &str) -> String {
    if let Some(subject) = subject::of_mod(&item.source, game_id) {
        return subject.character_name;
    }
    if let Some(entry) = catalog::mapping_entry(&item.group, game_id) {
        return entry.display_name;
    }
    let terms = |name: String| CharacterTerms { search_terms: catalog::alias_candidates(&name, game_id, None), name };
    let characters: Vec<_> = catalog::default_characters(game_id).into_iter().map(terms).collect();
    match match_character(&item.name, &characters) {
        name if name == OTHER_CHARACTER => match_character(&item.group, &characters),
        name => name,
    }
}

/// What became of the Mods.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Adopted {
    pub moved: Vec<String>,
    /// Those that stay in the game's folder, with the reason.
    pub failed: Vec<(String, String)>,
}

/// Moves the Mods into the library one after the other. Each is imported like any other, and only what arrived is
/// removed from the game's folder.
pub(super) fn adopt(mods: Vec<ForeignMod>, game_id: &str) -> Adopted {
    let mut result = Adopted::default();
    for item in mods {
        match adopt_one(&item, game_id) {
            Ok(()) => result.moved.push(item.name),
            Err(error) => {
                warn!("[Pak] {} stays in the game: {error:#}", item.source.display());
                result.failed.push((item.name, format!("{error:#}")));
            }
        }
    }
    result
}

fn adopt_one(item: &ForeignMod, game_id: &str) -> Result<()> {
    let result = local::import(&LocalImport {
        character_name: character_of(item, game_id),
        source: item.source.clone(),
        mod_name: item.name.clone(),
        game_id: game_id.into(),
        rename_duplicate: true,
        ..Default::default()
    })?;
    let target = result.target_path.context(t!("backend.pak.packagesMissing"))?;
    remove_copied(&item.source, &target)?;
    if item.off {
        let toggle = ModToggle {
            game_id: game_id.into(),
            character_name: result.character_name,
            mod_name: result.mod_name,
            ..Default::default()
        };
        apply_mod_toggle(&toggle, None)?;
    }
    Ok(())
}

/// Removes the files that are in the library now, and the folders they leave empty.
fn remove_copied(source: &Path, target: &Path) -> Result<()> {
    let size = |file: &Path| fs::metadata(file).map(|data| data.len()).ok();
    let (folder, copied): (_, Vec<PathBuf>) = if source.is_dir() {
        let files = walkdir::WalkDir::new(source).into_iter().flatten().filter(|entry| entry.file_type().is_file());
        (source, files.map(walkdir::DirEntry::into_path).collect())
    } else {
        (source.parent().unwrap_or(source), files::members(source).unwrap_or_default())
    };
    let arrived = |file: &PathBuf| {
        let there = target.join(file.strip_prefix(folder).unwrap_or(file));
        size(file).is_some_and(|here| size(&there) == Some(here))
    };
    let is_package = |file: &PathBuf| file.file_name().is_some_and(|name| files::is_package_file(&name.to_string_lossy()));
    ensure!(copied.iter().filter(|file| is_package(file)).all(arrived), t!("desktop.pakContents.foreign.incomplete"));
    for file in copied.iter().filter(|file| arrived(file)) {
        fs::remove_file(file).with_context(|| file.display().to_string())?;
    }
    if source.is_dir() {
        let folders = walkdir::WalkDir::new(source).contents_first(true).into_iter().flatten();
        for entry in folders.filter(|entry| entry.file_type().is_dir()) {
            remove_directory_if_empty(entry.path());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::test_files::{list, write};

    #[test]
    fn mods_of_others_are_found_one_by_one_without_the_managers_own() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        for file in [
            "pakchunk0-WindowsClient.pak",
            "AuroraMods/AU GRP - QAQR/甲 - x/x_P.pak",
            "AuroraMods/_SPF/spf.ini",
            "AuroraMods/zzz_Loose_99_P.pak",
            "AuroraMods/Off_P.pak.disabled",
            "AuroraMods/AU GRP - Alf/Coat/a_P.pak",
            "AuroraMods/AU GRP - Alf/DISABLED_Hat/b_P.pak",
            "AuroraMods/Notes/readme.txt",
            "~mods/Rosy/Red/c_P.pak",
            "~mods/Rosy/Blue/d_P.pak",
            "~mods/One/Paks/e_P.pak",
        ] {
            write(root, file, "");
        }
        let found = find(root, "AU GRP - QAQR");
        let found: Vec<_> = found.iter().map(|item| (item.name.as_str(), item.group.as_str(), item.off)).collect();
        assert_eq!(found, [
            ("Off", "", true),
            ("Loose", "", false),
            ("Coat", "Alf", false),
            ("Hat", "Alf", true),
            ("One", "", false),
            ("Blue", "Rosy", false),
            ("Red", "Rosy", false),
        ]);
    }

    #[test]
    fn only_what_arrived_in_the_library_leaves_the_game() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        for file in ["game/Coat/a_P.pak", "game/Coat/sub/readme.txt", "game/Coat/late.txt", "lib/Coat/a_P.pak", "lib/Coat/sub/readme.txt"] {
            write(root, file, "x");
        }
        remove_copied(&root.join("game/Coat"), &root.join("lib/Coat")).unwrap();
        assert_eq!(list(&root.join("game")), ["Coat", "Coat/late.txt"]);
        // A package that is only half there stays whole.
        for file in ["game/b_P.pak", "game/b_P.utoc", "game/b_P.ucas", "game/other.txt", "lib/b/b_P.pak"] {
            write(root, file, "x");
        }
        assert!(remove_copied(&root.join("game/b_P.pak"), &root.join("lib/b")).is_err());
        assert!(root.join("game/b_P.pak").exists());
        for file in ["lib/b/b_P.utoc", "lib/b/b_P.ucas"] {
            write(root, file, "x");
        }
        remove_copied(&root.join("game/b_P.pak"), &root.join("lib/b")).unwrap();
        assert_eq!(list(&root.join("game")), ["Coat", "Coat/late.txt", "other.txt"]);
    }
}
