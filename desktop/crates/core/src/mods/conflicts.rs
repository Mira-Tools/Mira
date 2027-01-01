//! Enabled Mods that replace the same thing. Scripts are compared within a character, Unreal packages with every enabled
//! Mod of the game: they are loaded together, whoever they are filed under.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, MutexGuard, PoisonError},
    time::SystemTime,
};

use super::ini_files::{self, Script};
use crate::{
    characters::{directories, inventory::ModFolder},
    games::{
        definitions::{ARKNIGHTS, DISABLED_PREFIX},
        pak::{self, DeployedMod, contents::{self, Asset}},
        settings,
    },
    prelude::*,
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Conflict {
    /// The buffer hash both replace, or `pak:` and the asset's id.
    pub hash: String,
    /// A Mod of another character as `<character>/<Mod>`.
    pub mods: Vec<String>,
    /// How many Unreal assets the same packages share.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assets: Option<usize>,
    /// Those assets.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shared: Vec<Asset>,
}

/// The conflicts of one character.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CharacterConflicts {
    pub character_name: String,
    pub conflicts: Vec<Conflict>,
}

struct Cached {
    signature: Vec<(String, Option<SystemTime>)>,
    conflicts: Vec<Conflict>,
}

fn cache() -> MutexGuard<'static, HashMap<PathBuf, Cached>> {
    static CACHE: LazyLock<Mutex<HashMap<PathBuf, Cached>>> = LazyLock::new(Default::default);
    CACHE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Forgets what was found for a character, or for all of them.
pub fn clear_conflict_cache(character_name: Option<&str>, game_id: &str) {
    match character_name {
        None => cache().clear(),
        Some(name) => {
            if let Some(folder) = directories::resolve_character_path(name, game_id) {
                cache().remove(&folder);
            }
        }
    }
}

/// The hashes a script replaces buffers by.
fn script_hashes(script: &Script) -> Vec<String> {
    let Ok(text) = ini_files::read_script(script) else { return Vec::new() };
    text.lines()
        .filter_map(|line| {
            let (field, value) = line.trim().split_once('=')?;
            let value = value.trim_start();
            let end = value.find(|digit: char| !digit.is_ascii_hexdigit()).unwrap_or(value.len());
            (field.trim_end().eq_ignore_ascii_case("hash") && end > 0).then(|| value[..end].to_ascii_lowercase())
        })
        .collect()
}

/// The buffers the scripts of a Mod replace.
fn replaced(mod_dir: &Path) -> Result<Vec<String>> {
    Ok(ini_files::mod_scripts(mod_dir)?.iter().flat_map(script_hashes).collect())
}

/// Enabled Mods of other characters that a character's can conflict with.
fn outside(character_dir: &Path, enabled: &[DeployedMod]) -> Vec<(String, PathBuf)> {
    let others = enabled.iter().filter(|item| item.path.parent().is_none_or(|folder| !paths::same(folder, character_dir)));
    others.map(|item| (format!("{}/{}", item.character, item.name), item.path.clone())).collect()
}

fn mod_folders(character_dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    let mut folders = Vec::new();
    for entry in std::fs::read_dir(character_dir).with_context(|| character_dir.display().to_string())? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            folders.push((entry.file_name().to_string_lossy().into_owned(), entry.path()));
        }
    }
    Ok(folders)
}

/// The page has already listed the primary loader's folders. Only those and the pending
/// choices among them participate, never a companion loader's Mods.
pub(super) fn from_listing(
    character_dir: &Path,
    folders: &[ModFolder],
    selected: &[String],
    game_id: &str,
) -> Result<Vec<Conflict>> {
    let participating = folders.iter().filter(|folder| folder.enabled || selected.contains(&folder.mod_name));
    let involved = participating.map(|folder| (folder.name.clone(), folder.path.clone())).collect::<Vec<_>>();
    let others = outside(character_dir, &pak::enabled_mods(game_id));
    if selected.is_empty() { enabled_conflicts(character_dir, involved, others) } else { compare(involved, others) }
}

/// The conflicts between the enabled Mods in a character's folder.
pub fn detect_conflicts(character_dir: &Path, game_id: &str) -> Result<Vec<Conflict>> {
    detect_among(character_dir, &pak::enabled_mods(game_id))
}

fn detect_among(character_dir: &Path, enabled_mods: &[DeployedMod]) -> Result<Vec<Conflict>> {
    let mut enabled = mod_folders(character_dir)?;
    enabled.retain(|(name, _)| !name.starts_with(DISABLED_PREFIX));
    if enabled.is_empty() {
        return Ok(Vec::new());
    }
    enabled_conflicts(character_dir, enabled, outside(character_dir, enabled_mods))
}

fn enabled_conflicts(
    character_dir: &Path,
    enabled: Vec<(String, PathBuf)>,
    others: Vec<(String, PathBuf)>,
) -> Result<Vec<Conflict>> {
    if enabled.is_empty() || enabled.len() + others.len() < 2 {
        return Ok(Vec::new());
    }
    // A Mod's folder changes its time when a script directly inside it is replaced.
    let mut signature: Vec<_> = enabled
        .iter()
        .chain(&others)
        .map(|(name, path)| (name.clone(), path.metadata().and_then(|data| data.modified()).ok()))
        .collect();
    signature.sort();
    if let Some(cached) = cache().get(character_dir)
        && cached.signature == signature
    {
        return Ok(cached.conflicts.clone());
    }
    let conflicts = compare(enabled, others)?;
    cache().insert(character_dir.to_owned(), Cached { signature, conflicts: conflicts.clone() });
    Ok(conflicts)
}

/// Like [`detect_conflicts`], as if `selected` were enabled too.
pub fn detect_conflicts_with(character_dir: &Path, selected: &[String], game_id: &str) -> Result<Vec<Conflict>> {
    let mut folders = mod_folders(character_dir)?;
    folders.retain(|(name, _)| match name.strip_prefix(DISABLED_PREFIX) {
        Some(name) => selected.iter().any(|selected| selected == name),
        None => true,
    });
    let others = outside(character_dir, &pak::enabled_mods(game_id));
    compare(folders, others)
}

/// The conflicts of `folders` with each other and with `others`, but not those of `others` alone.
fn compare(folders: Vec<(String, PathBuf)>, others: Vec<(String, PathBuf)>) -> Result<Vec<Conflict>> {
    let mut conflicts = shared_buffers(&folders)?;
    conflicts.extend(shared_assets(&folders, &others));
    Ok(conflicts)
}

fn label(name: &str) -> &str {
    name.strip_prefix(DISABLED_PREFIX).unwrap_or(name)
}

fn shared_buffers(folders: &[(String, PathBuf)]) -> Result<Vec<Conflict>> {
    let readers: Vec<_> = folders.iter().map(|(_, path)| || replaced(path)).collect();
    let mut order: Vec<String> = Vec::new();
    let mut owners: HashMap<String, Vec<&str>> = HashMap::new();
    for ((name, _), replaced) in folders.iter().zip(task::parallel(readers, 8)) {
        for hash in replaced? {
            let mods = owners.entry(hash).or_insert_with_key(|hash| {
                order.push(hash.clone());
                Vec::new()
            });
            if !mods.contains(&label(name)) {
                mods.push(label(name));
            }
        }
    }
    let conflicts = order.into_iter().filter_map(|hash| {
        let mods = owners.remove(&hash).filter(|mods| mods.len() > 1)?;
        Some(Conflict { hash, mods: mods.into_iter().map(str::to_owned).collect(), ..Default::default() })
    });
    Ok(conflicts.collect())
}

/// Two outfits of one character share dozens of assets. That is one conflict to decide on.
fn shared_assets(folders: &[(String, PathBuf)], others: &[(String, PathBuf)]) -> Vec<Conflict> {
    let mods: Vec<_> = folders.iter().chain(others).collect();
    let readers: Vec<_> = mods.iter().map(|(_, path)| || contents::of_mod(path)).collect();
    let packages = task::parallel(readers, 8);
    let lists = packages.iter().map(|packages| packages.iter().flat_map(|(_, contents)| &contents.assets));
    let shared = contents::shared(lists).into_iter().filter(|(owners, _)| owners[0] < folders.len());
    let conflict = |(owners, assets): (Vec<usize>, Vec<Asset>)| Conflict {
        hash: format!("pak:{:016x}", assets[0].id),
        mods: owners.into_iter().map(|place| label(&mods[place].0).to_owned()).collect(),
        assets: Some(assets.len()),
        shared: assets,
    };
    shared.map(conflict).collect()
}

/// The conflicts of one character of the current game, or of every character that has some.
pub fn detect_mod_conflicts(character_name: Option<&str>) -> Result<Vec<CharacterConflicts>> {
    let game_id = settings::active_game_id();
    // Its parts exclude each other when they are switched, and below them are no scripts to read.
    if game_id == ARKNIGHTS {
        return Ok(Vec::new());
    }
    let Some(mods_path) = settings::mods_path(&game_id).filter(|folder| folder.exists()) else {
        return Ok(Vec::new());
    };
    if let Some(name) = character_name {
        let Some(entry) = directories::resolve_character_folder(name, &game_id) else { return Ok(Vec::new()) };
        let conflicts = detect_conflicts(&entry.root, &game_id)?;
        return Ok(vec![CharacterConflicts { character_name: entry.display_name, conflicts }]);
    }
    let enabled = pak::enabled_mods(&game_id);
    let mut found = Vec::new();
    for entry in directories::list_character_directories(&mods_path, &game_id) {
        let conflicts = detect_among(&entry.root, &enabled)?;
        if !conflicts.is_empty() {
            found.push(CharacterConflicts { character_name: entry.display_name, conflicts });
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn mods_with_a_hash_in_common_conflict_once_they_are_enabled_or_selected() {
        let folder = tempfile::tempdir().unwrap();
        let write = |name: &str, text: &str| {
            let file = folder.path().join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        };
        write("A/mod.ini", "[TextureOverrideBody]\nhash = ABCD1234 ; body\nhash=11112222\n; hash = 99999999\n");
        write("B/sub/b.ini", "[TextureOverrideBody]\n  Hash = abcd1234\n");
        write("DISABLED_C/c.ini", "hash = 11112222\nhash = 99999999");
        let conflicts = detect_conflicts(folder.path(), "endfield").unwrap();
        assert_eq!(conflicts, [Conflict { hash: "abcd1234".into(), mods: vec!["A".into(), "B".into()], ..Default::default() }]);
        let with = detect_conflicts_with(folder.path(), &["C".into()], "endfield").unwrap();
        let listed = crate::characters::inventory::read_listing(folder.path()).unwrap().mods;
        assert_eq!(from_listing(folder.path(), &listed, &[], "endfield").unwrap(), conflicts);
        assert_eq!(from_listing(folder.path(), &listed, &["C".into()], "endfield").unwrap(), with);
        assert_eq!(with.iter().map(|item| (item.hash.as_str(), item.mods.join("/"))).collect::<Vec<_>>(), [
            ("abcd1234", "A/B".to_owned()),
            ("11112222", "A/C".to_owned()),
        ]);
        fs::rename(folder.path().join("B"), folder.path().join("DISABLED_B")).unwrap();
        assert_eq!(detect_conflicts(folder.path(), "endfield").unwrap(), []);
    }
    #[test]
    fn packages_conflict_across_characters_and_say_what_they_share() {
        use crate::games::{pak::contents::samples::{ids, table}, test_files::write};
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let (body, skin) = ("/Game/Hero/Alf/SK_Body", "/Game/Hero/Alf/T_Skin");
        let hidden = ids(&[contents::package_id(skin)]);
        for (name, table) in [
            ("阿芙/A", table(&[body, skin])),
            ("阿芙/B", table(&["/Game/Other"])),
            ("功能/C", table(&[body, "/Game/Mine"])),
            ("功能/D", hidden),
            ("功能/E", table(&["/Game/Mine"])),
        ] {
            write(root, &format!("{name}/x_P.utoc"), table);
            write(root, &format!("{name}/x_P.ucas"), "");
            write(root, &format!("{name}/x_P.pak"), "");
        }
        let mods = |character: &str, names: &[&str], full: bool| -> Vec<(String, PathBuf)> {
            let label = |name: &str| if full { format!("{character}/{name}") } else { name.to_owned() };
            names.iter().map(|name| (label(name), root.join(character).join(name))).collect()
        };
        let found = compare(mods("阿芙", &["A", "B"], false), mods("功能", &["C", "D", "E"], true)).unwrap();
        let shown: Vec<_> = found
            .iter()
            .map(|conflict| (conflict.mods.join(" "), conflict.assets, conflict.shared[0].path.as_str()))
            .collect();
        // C and E share something as well, but that is not this character's.
        assert_eq!(shown, [("A 功能/C".to_owned(), Some(1), body), ("A 功能/D".to_owned(), Some(1), skin)]);
    }
}
