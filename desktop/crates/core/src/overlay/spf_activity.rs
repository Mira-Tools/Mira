//! Who is on screen in Silver Palace, and in which Mods. SPF knows the characters and the Mods with a manifest; a Mod that
//! is only a package is found by the meshes it replaces.

use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex, PoisonError},
};

use super::activity_tracker::{ActiveMod, Activity, ActivityStatus};
use crate::{
    characters::{catalog, shelves},
    games::{
        definitions::{DISABLED_PREFIX, SILVER_PALACE},
        endfield::control_pipe::Failure,
        pak::{
            self,
            contents::{self, package_id},
            spf::{self, pipe::{self, Active}},
        },
    },
    mods::loaders,
    prelude::*,
};

/// A Mod of the running game that replaces files.
#[derive(Clone, Debug, PartialEq)]
struct Worn {
    name: ActiveMod,
    /// The assets of its packages.
    assets: HashSet<u64>,
}

/// What the run has, read once: its packages stay as they are. The folders are its key.
static RUN: Mutex<(Vec<PathBuf>, Vec<Worn>)> = Mutex::new((Vec::new(), Vec::new()));
static LAST: Mutex<Option<Activity>> = Mutex::new(None);

/// The Mod of a folder in the library. A folder that is known stays what it is.
fn identify(library: &Path, folder: &Path) -> Option<ActiveMod> {
    static KNOWN: LazyLock<Mutex<HashMap<PathBuf, ActiveMod>>> = LazyLock::new(Default::default);
    const MOST: usize = 1000;
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(item) = known.get(folder) {
        return Some(item.clone());
    }
    let place = shelves::identify(library, folder)?;
    let name = place.rest.first()?;
    let item = ActiveMod {
        character_name: place.name,
        mod_name: name.strip_prefix(DISABLED_PREFIX).unwrap_or(name).to_owned(),
    };
    if known.len() >= MOST {
        known.clear();
    }
    known.insert(folder.to_path_buf(), item.clone());
    Some(item)
}

fn worn(library: &Path, folders: Vec<PathBuf>) -> Vec<Worn> {
    let mut run = RUN.lock().unwrap_or_else(PoisonError::into_inner);
    if run.0 != folders {
        let read = |folder: &PathBuf| {
            let packages = contents::of_mod(folder);
            let assets: HashSet<u64> = packages.iter().flat_map(|(_, contents)| contents.assets.iter().map(|asset| asset.id)).collect();
            let has_any = !assets.is_empty();
            Some(Worn { name: identify(library, folder).filter(|_| has_any)?, assets })
        };
        *run = (folders.clone(), folders.iter().filter_map(read).collect());
    }
    run.1.clone()
}

/// `/Game/x/SK_Body.SK_Body` is an object in the asset `/Game/x/SK_Body`.
fn asset_of(mesh: &str) -> u64 {
    let (folder, name) = mesh.rsplit_once('/').unwrap_or(("", mesh));
    package_id(&format!("{folder}/{}", name.split('.').next().unwrap_or(name)))
}

/// The player's character and Mods come first.
fn found(
    active: &Active,
    worn: &[Worn],
    mod_of: impl Fn(&Path) -> Option<ActiveMod>,
    name_of: impl Fn(&str) -> Option<String>,
) -> Activity {
    let mut characters: Vec<(bool, String)> = Vec::new();
    let mut mods: Vec<(bool, ActiveMod)> = Vec::new();
    let mut add = |is_player: bool, name: &ActiveMod| match mods.iter_mut().find(|(_, known)| known == name) {
        Some((known, _)) => *known |= is_player,
        None => mods.push((is_player, name.clone())),
    };
    for item in active.mods.iter().filter(|item| item.on_screen || item.player) {
        if let Some(own) = mod_of(Path::new(&item.root)) {
            add(item.player, &own);
        }
    }
    for character in active.characters.iter().filter(|character| character.on_screen || character.player) {
        if let Some(name) = name_of(&character.code)
            && !characters.iter().any(|(_, known)| *known == name)
        {
            characters.push((character.player, name));
        }
        let meshes: Vec<u64> = character.meshes.iter().chain([&character.mesh]).map(|mesh| asset_of(mesh)).collect();
        for own in worn.iter().filter(|own| meshes.iter().any(|mesh| own.assets.contains(mesh))) {
            add(character.player, &own.name);
        }
    }
    characters.sort_by_key(|(is_player, _)| !is_player);
    mods.sort_by_key(|(is_player, _)| !is_player);
    Activity {
        status: ActivityStatus::Live,
        mods: mods.into_iter().map(|(_, name)| name).collect(),
        characters: characters.into_iter().map(|(_, name)| name).collect(),
        sampled_at: Some(chrono::Utc::now().timestamp_millis()),
    }
}

/// Asks the running game, unless it is busy with something else. Then the answer is the one from before.
pub(super) fn read() -> Activity {
    let control = spf::control();
    let of = |status| Activity { status, ..Default::default() };
    let activity = match pipe::active_if_free(&control) {
        Ok(None) => return LAST.lock().unwrap_or_else(PoisonError::into_inner).clone().unwrap_or_else(|| of(ActivityStatus::Waiting)),
        Ok(Some(active)) => {
            let library = loaders::loader_mods_root(SILVER_PALACE, "pak");
            let worn = worn(&library, pak::mods_in_game(SILVER_PALACE).unwrap_or_default());
            let name_of = |code: &str| catalog::mapping_entry(code, SILVER_PALACE).map(|entry| entry.display_name);
            found(&active, &worn, |root| identify(&library, root), name_of)
        }
        Err(error) if error.failure == Failure::TooOld || error.remote() == Some("unknown_command") => {
            of(ActivityStatus::Unsupported)
        }
        Err(_) => of(ActivityStatus::Waiting),
    };
    *LAST.lock().unwrap_or_else(PoisonError::into_inner) = Some(activity.clone());
    activity
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mods_are_found_by_their_manifest_or_by_the_meshes_they_replace() {
        const BODY: &str = "/Game/ArtRes/CharRes/Hero/Alf/Default/Role/Meshes/Combat/SK_AlfDefault_C_Body01";
        let named = |character: &str, name: &str| ActiveMod { character_name: character.into(), mod_name: name.into() };
        let worn = |name: &str, assets: &[&str]| Worn {
            name: named("阿芙", name),
            assets: assets.iter().map(|path| package_id(path)).collect(),
        };
        let run = [worn("Body", &[BODY]), worn("Other", &["/Game/x"])];
        let mod_of = |root: &Path| {
            let name = root.components().nth(3)?.as_os_str().to_str()?;
            Some(named(if name == "Hat" { "米娅" } else { "阿芙" }, name))
        };
        let active: Active = serde_json::from_value(json!({
            "mods": [{ "index": 1, "id": "hat", "root": r"D:\Mods\Hat", "onScreen": true },
                { "index": 0, "id": "coat", "root": r"D:\Mods\Coat\sub", "player": true },
                { "index": 2, "id": "other", "root": r"D:\Mods\Other" }],
            "characters": [{ "code": "Mia", "onScreen": true, "role": "team" }, { "code": "Guard", "onScreen": true },
                { "code": "Alf", "player": true, "mesh": format!("{BODY}.SK_AlfDefault_C_Body01"), "meshes": [] },
                { "code": "Lee" }],
        }))
        .unwrap();
        let name_of = |code: &str| match code {
            "Alf" => Some("阿芙".to_owned()),
            "Mia" => Some("米娅".to_owned()),
            "Lee" => Some("李".to_owned()),
            _ => None,
        };
        let seen = found(&active, &run, mod_of, name_of);
        assert_eq!(seen.characters, ["阿芙", "米娅"]);
        assert_eq!(seen.mods, [named("阿芙", "Coat"), named("阿芙", "Body"), named("米娅", "Hat")]);
        assert_eq!(seen.status, ActivityStatus::Live);
    }
}
