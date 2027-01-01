//! Disk space, covers and earlier imports of Arknights.

use std::collections::HashMap;

pub use crate::games::arknights::{
    covers::{COVERS_LEFT, left as arknights_covers_left},
    import_log::{IMPORTS_CHANGED, Import},
    removal::Removed,
    sets::Switched,
    storage::{Amount, Cleared, Copy, Database, Found, Item, Same, Versions},
};
use crate::{
    games::arknights::{import_log, layout::ModName, removal, storage},
    prelude::*,
};

/// What the versions take, by kind and by when they were used last.
pub fn arknights_storage_versions(cancel: &CancelToken) -> Result<Versions> {
    operation_log::run("arknights:storage-versions", (), || storage::versions(cancel))
}

/// Versions of one part with the same content. Reads the files that could be the same.
pub fn arknights_storage_duplicates(cancel: &CancelToken) -> Result<Vec<Same>> {
    operation_log::run("arknights:storage-duplicates", (), || storage::duplicates(cancel))
}

/// What there is beside the versions. What each takes is asked for one by one.
pub fn arknights_storage_items() -> Vec<Item> {
    storage::present()
}

pub fn arknights_storage_item(item: Item) -> Result<Option<Found>> {
    operation_log::run("arknights:storage-item", item.id(), || storage::find(item))
}

pub fn arknights_storage_clear(item: Item) -> Result<Cleared> {
    operation_log::run("maintenance:clear-arknights", item.id(), || storage::clear(item))
}

pub fn arknights_storage_database() -> Result<Database> {
    operation_log::run("arknights:storage-database", (), storage::database)
}

/// Writes the database anew without what it does not use any more.
pub fn arknights_storage_compact() -> Result<Cleared> {
    operation_log::run("maintenance:clear-database", (), storage::compact)
}

pub fn arknights_storage_clear_covers() -> Result<Cleared> {
    operation_log::run("maintenance:clear-covers", (), storage::clear_orphaned_covers)
}

/// Moves versions to the recycle bin.
pub fn arknights_storage_remove(names: &[ModName]) -> Result<Removed> {
    operation_log::run("arknights:storage-remove", (), || removal::remove(names))
}

pub fn arknights_imports() -> Result<Vec<Import>> {
    operation_log::run("arknights:imports", (), import_log::list)
}

/// What each import takes, by its id.
pub fn arknights_import_sizes(cancel: &CancelToken) -> Result<HashMap<String, u64>> {
    operation_log::run("arknights:import-sizes", (), || import_log::sizes(cancel))
}

/// The versions of an import that are still there, and whether each is in use.
pub fn arknights_import_versions(id: &str) -> Result<Vec<(ModName, bool)>> {
    operation_log::run("arknights:import-versions", id, || import_log::versions(id))
}

/// Uses all versions of an import or switches them off.
pub fn arknights_import_switch(id: &str, on: bool) -> Result<Switched> {
    operation_log::run("arknights:use-versions", (), || import_log::switch(id, on))
}

pub fn arknights_import_remove(id: &str) -> Result<Removed> {
    operation_log::run("arknights:import-remove", id, || import_log::remove(id))
}
