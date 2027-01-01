//! Presets to and from others, versions that take turns, and global keys.

use std::{collections::HashSet, fs};

use crate::{
    games::arknights::{hotkeys, layout::ModName, preset_exchange, rotation},
    prelude::*,
    presets::service::{self as presets, Preset},
    support::{
        dialogs::{self, FileFilter, PickOptions},
        json_store,
    },
};

pub use crate::games::arknights::{
    hotkeys::{Action as HotkeyAction, HOTKEY_SAID, HOTKEYS_CHANGED, HotkeyRow, HotkeyRows, Said},
    preset_exchange::{ImportPlan, Item, PlannedItem, PlannedPreset, Presence},
    rotation::{Addition, Entry, Hours, POOLS_CHANGED, Pool, Turn, Turned, When},
};

/// A file with more than this is no list of presets.
const FILE_LIMIT: u64 = 16 << 20;

/// The versions in use that make room when a preset of chosen parts is used, by character and Mod.
pub fn arknights_displaced(preset_id: &str) -> Result<HashSet<(String, String)>> {
    operation_log::run("arknights:preset-displaced", preset_id, || presets::preset_displaced(preset_id))
}

/// What parts are called, by their keys.
pub fn arknights_part_names(keys: &[String]) -> Vec<String> {
    preset_exchange::part_names(keys)
}

/// What a preset from someone else still misses, with the parts of each in words.
pub fn arknights_wanted(preset: &Preset) -> Vec<(Item, String)> {
    preset_exchange::wanted(preset)
}

fn filters() -> Vec<FileFilter> {
    vec![FileFilter { name: "JSON".into(), extensions: vec!["json".into()] }]
}

/// Asks for a file and writes presets into it. Nothing when the dialog was closed.
pub fn arknights_share_file(ids: &[String], name: &str) -> Result<Option<PathBuf>> {
    let name: String = name.chars().map(|letter| if r#"\/:*?"<>|"#.contains(letter) { '_' } else { letter }).collect();
    let options = PickOptions {
        title: t!("backend.ipc.settings.exportPresets"),
        default_path: Some(format!("{name}.json").into()),
        filters: filters(),
    };
    let Some(file) = dialogs::save_file(&options) else { return Ok(None) };
    operation_log::run("arknights:share-presets", json!({ "path": file, "count": ids.len() }), || {
        preset_exchange::write(&file, ids)?;
        Ok(Some(file.clone()))
    })
}

/// Presets as one line of text.
pub fn arknights_share_text(ids: &[String]) -> Result<String> {
    operation_log::run("arknights:share-presets", json!({ "count": ids.len() }), || {
        preset_exchange::to_text(&preset_exchange::document(ids)?)
    })
}

/// Asks for a file and looks for what its presets name. Nothing when the dialog was closed.
pub fn arknights_open_shared() -> Result<Option<ImportPlan>> {
    let options = PickOptions { title: t!("backend.ipc.settings.importPresets"), filters: filters(), ..Default::default() };
    let Some(file) = dialogs::pick_file(&options) else { return Ok(None) };
    operation_log::run("arknights:open-presets", json!({ "path": file }), || {
        ensure!(fs::metadata(&file)?.len() <= FILE_LIMIT, t!("desktop.ark.sets.tooLarge"));
        preset_exchange::import_document(&json_store::read_text(&file)?).map(Some)
    })
}

/// Looks for what the presets in a text name.
pub fn arknights_read_shared(text: &str) -> Result<ImportPlan> {
    operation_log::run("arknights:open-presets", (), || preset_exchange::import_document(text))
}

/// Adds the presets of a plan. Nothing is switched.
pub fn arknights_save_shared(plan: ImportPlan) -> Result<Vec<Preset>> {
    operation_log::run("arknights:save-presets", json!({ "count": plan.presets.len() }), || preset_exchange::save(plan))
}

pub fn arknights_pools() -> Vec<Pool> {
    rotation::pools()
}

/// Saves a pool, a new one without an id.
pub fn arknights_save_pool(pool: Pool) -> Result<Pool> {
    operation_log::run("arknights:save-pool", json!({ "id": pool.id, "name": pool.name }), || rotation::save(pool))
}

pub fn arknights_remove_pool(id: &str) -> Result<()> {
    operation_log::run("arknights:remove-pool", id, || rotation::remove(id))
}

/// Gives a pool its next entry, or every pool that is on.
pub fn arknights_next_turn(id: Option<&str>) -> Result<Turned> {
    operation_log::run("arknights:next-turn", id, || rotation::next(id))
}

/// Versions of the same package for other parts of the operator.
pub fn arknights_companions(version: &ModName) -> Result<Vec<ModName>> {
    operation_log::run("arknights:companions", version, || rotation::companions(version))
}

/// Lets a version take turns, in a pool or in a new one.
pub fn arknights_add_to_pool(addition: &Addition) -> Result<Pool> {
    operation_log::run("arknights:add-to-pool", &addition.version, || rotation::add(addition))
}

/// A new pool with every version of a part.
pub fn arknights_pool_of_part(part: &str) -> Result<Pool> {
    operation_log::run("arknights:pool-of-part", part, || rotation::add_part(part))
}

/// What can have a global key in the current game.
pub fn hotkey_rows() -> HotkeyRows {
    hotkeys::rows()
}

/// Gives something a key of the form `Ctrl+Alt+F`, or takes it away.
pub fn set_hotkey(action: &HotkeyAction, keys: Option<&str>) -> Result<()> {
    operation_log::run("hotkey:set", json!({ "action": action.id(), "keys": keys }), || hotkeys::set(action, keys))
}
