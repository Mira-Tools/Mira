//! Moves several versions to the recycle bin in one step.

use super::{
    GAME, history,
    layout::{self, ModName},
    service,
    sets,
};
use crate::{
    desktop::notifications::{ALL_CHARACTERS, ModsChanged, notify_character_list_changed},
    mods::{conflicts, metadata},
    prelude::*,
    system::files,
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Removed {
    pub removed: usize,
    /// What stayed where it was, and why.
    pub failed: Vec<(ModName, String)>,
}

/// Switches the versions off together, so that the game and the files for it let go of them, and
/// then moves their folders. One that cannot be moved does not keep the others.
pub fn remove(names: &[ModName]) -> Result<Removed> {
    let library = service::paths().library;
    let is_used = |name: &&ModName| {
        let root = layout::character_root(&library, &name.character_name);
        layout::resolve_mod(&root, &name.mod_name).is_some_and(|version| version.enabled)
    };
    let used: Vec<_> = names.iter().filter(is_used).cloned().collect();
    history::because(history::Reason::Removal, || sets::switch(Vec::new(), used))?;
    let mut done = Removed::default();
    for name in names {
        let removal = || -> Result<()> {
            let folder = service::resolve_mod(&name.character_name, &name.mod_name)?;
            files::move_path_to_recycle_bin(&folder, "remove versions")?;
            if let Some(part) = folder.parent() {
                layout::prune(&library, part);
            }
            metadata::unpin(&name.character_name, &name.mod_name, GAME)
        };
        match removal() {
            Ok(()) => done.removed += 1,
            Err(error) => done.failed.push((name.clone(), format!("{error:#}"))),
        }
    }
    if done.removed > 0 {
        conflicts::clear_conflict_cache(None, GAME);
        notify_character_list_changed(ModsChanged::of(GAME, ALL_CHARACTERS));
    }
    Ok(done)
}
