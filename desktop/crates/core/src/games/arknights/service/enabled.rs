//! Which Mods are on, and what they give to builds. Reading them all takes a moment, so what a
//! launch read serves the switches after it.

use std::{collections::HashMap, sync::Arc};

use super::{
    super::{
        GAME, files, layout,
        plan::{self, ModEntry, ModIds, Plan, Supply},
        problems,
        reload::Concern,
    },
    library::{paths, validate_library},
    state,
    switching::Staged,
};
use crate::{
    characters::{directories, hidden},
    prelude::*,
};

/// What was read of a library, as long as nobody changed it.
pub(super) struct Known {
    library: PathBuf,
    plan: Arc<Plan>,
}

/// The enabled Mods in the order they are laid over each other. Hidden characters have none.
pub fn enabled_entries() -> Result<Vec<ModEntry>> {
    let library = paths().library;
    validate_library(&library, None)?;
    if !layout::is_current(&library) {
        return Ok(Vec::new());
    }
    let inventory = directories::read_character_inventory(&library, GAME)?;
    let hidden = hidden::HiddenNames::of(GAME);
    let mut entries = Vec::new();
    for character in inventory.entries.iter().filter(|character| !hidden.contains(&character.display_name)) {
        let mods = inventory.listings.get(&character.root).map(|own| own.mods.as_slice()).unwrap_or_default();
        entries.extend(mods.iter().filter(|version| version.enabled).map(|version| ModEntry {
            path: version.path.clone(),
            name: format!("{}/{}", character.display_name, version.mod_name),
        }));
    }
    Ok(plan::in_order(entries))
}

fn keep(library: PathBuf, plan: Plan) -> Arc<Plan> {
    let plan = Arc::new(plan);
    let reasons = |plan: &Plan| plan.refused.iter().map(|it| (it.id.clone(), it.reason.clone())).collect::<Vec<_>>();
    let changed = state::with(|state| {
        let before = state.known.as_ref().map(|known| reasons(&known.plan)).unwrap_or_default();
        state.known = Some(Known { library, plan: plan.clone() });
        before != reasons(&plan)
    });
    if changed {
        problems::announce();
    }
    plan
}

/// Reads every enabled Mod, including what was edited outside of the manager.
pub(super) fn read_plan() -> Result<Arc<Plan>> {
    let library = paths().library;
    let plan = plan::read(&library, enabled_entries()?, None)?;
    Ok(keep(library, plan))
}

fn known_plan() -> Option<Arc<Plan>> {
    let library = paths().library;
    state::with(|state| state.known.as_ref().filter(|known| known.library == library).map(|known| known.plan.clone()))
}

/// What the enabled Mods give to builds, read when that is not known.
pub fn current_plan() -> Result<Arc<Plan>> {
    known_plan().map_or_else(read_plan, Ok)
}

/// What is known of each enabled Mod without reading anything.
pub fn known_supplies() -> HashMap<PathBuf, Arc<Supply>> {
    let plan = known_plan().unwrap_or_default();
    plan.mods.iter().map(|supply| (supply.entry.path.clone(), supply.clone())).collect()
}

/// Files of the library were changed by something other than a switch.
pub fn on_mods_changed(game_id: &str) {
    if game_id == GAME {
        state::with(|state| state.known = None);
    }
}

/// The list after some switches, without going through the library's folders for it again.
fn switched(plan: &Plan, staged: &[Staged]) -> Vec<ModEntry> {
    let entries = plan.mods.iter().map(|supply| &supply.entry).chain(plan.refused.iter().map(|refused| &refused.entry));
    let mut entries: HashMap<PathBuf, ModEntry> = entries.map(|entry| (entry.path.clone(), entry.clone())).collect();
    for item in staged {
        entries.remove(&item.current);
        entries.remove(&item.target);
        if item.enable {
            entries.insert(item.target.clone(), ModEntry { path: item.target.clone(), name: item.name.id() });
        }
    }
    plan::in_order(entries.into_values().collect())
}

/// Takes switches into account and says what they are about. Only for whoever holds the library.
pub(super) fn follow(staged: &[Staged]) -> Result<Concern> {
    let library = paths().library;
    let before = known_plan();
    if let Some(before) = &before {
        // The Mods that were switched are read again, all others stay as they are known.
        let mut others = Plan::clone(before);
        others
            .mods
            .retain(|supply| !staged.iter().any(|item| [&item.current, &item.target].contains(&&supply.entry.path)));
        let plan = plan::read(&library, switched(before, staged), Some(&others))?;
        keep(library.clone(), plan);
    }
    let after = known_plan();
    let ids = ModIds::load(&library);
    let mut concern = Concern::default();
    for item in staged {
        let id = ids.of(&item.target);
        let of = |plan: &Option<Arc<Plan>>| plan.as_ref().and_then(|plan| plan.supply(&id)).cloned();
        let supply = if item.enable { of(&after) } else { of(&before) };
        match supply {
            Some(supply) => concern.bundles.extend(supply.shares.keys().cloned()),
            // Not known yet, or it could not be read when it was on.
            None => {
                let found = files::assert_loadable(&item.target, None);
                concern.bundles.extend(found.into_iter().flat_map(|found| found.identities).map(|own| own.bundle));
            }
        }
        if item.enable {
            concern.mods.insert(id);
        } else {
            concern.mods.remove(&id);
            concern.switched_off.insert(id);
        }
    }
    Ok(concern)
}
