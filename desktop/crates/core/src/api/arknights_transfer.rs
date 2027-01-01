//! The phone in the same network and the watched folder.

use std::{path::PathBuf, sync::Arc};

use serde_json::json;

pub use crate::games::arknights::{
    transfer::{
        Connection, Entry, Failed, Hello, PHONES, Phone, Received, RemoteMod, Search, Sent, Side, TRANSFERRING,
        WRONG_CODE, address, forget_connection, is_running, last_address, reconnect, search, total_size,
    },
    watch_folder::{FILES_FOUND, FOLDER_CHANGED},
};
use crate::{
    error::Result,
    games::arknights::{
        layout::ModName,
        pack::PackPresets,
        preset_exchange::{self, ImportPlan},
        transfer, watch_folder,
    },
    support::{
        dialogs::{self, PickOptions},
        operation_log,
    },
};

/// Connects to the address as it was typed. Without a code the one behind its `#` counts.
pub fn arknights_phone_connect(address: &str, code: &str) -> Result<(Connection, Hello)> {
    // Neither the code nor an address that may hold it goes into the log.
    operation_log::run("arknights:phone-connect", (), || transfer::connect(address, code))
}

/// What the phone and this library have, compared. It can take a hash of some bundles.
pub fn arknights_phone_compare(connection: &Connection) -> Result<Vec<Entry>> {
    operation_log::run("arknights:phone-compare", (), || transfer::compare(connection))
}

/// Gets versions and imports them, as a job the user can stop. Returns when it ends.
pub fn arknights_phone_receive(connection: &Connection, versions: Vec<Arc<RemoteMod>>) -> Result<Received> {
    let input = json!({ "count": versions.len() });
    operation_log::run("import:arknights-phone", input, || transfer::receive(connection, versions))
}

/// Sends versions, as a job the user can stop. Returns when it ends.
pub fn arknights_phone_send(connection: &Connection, versions: &[ModName]) -> Result<Sent> {
    operation_log::run("arknights:phone-send", json!({ "count": versions.len() }), || {
        transfer::send(connection, versions)
    })
}

/// Reads the presets of the phone. Save the answer with
/// [`arknights_save_shared`](super::arknights_sets::arknights_save_shared).
pub fn arknights_phone_receive_presets(connection: &Connection) -> Result<ImportPlan> {
    operation_log::run("arknights:phone-presets", (), || transfer::receive_presets(connection))
}

/// Adds presets of this library on the phone and returns how many it took.
pub fn arknights_phone_send_presets(connection: &Connection, ids: &[String]) -> Result<usize> {
    operation_log::run("arknights:phone-send-presets", (), || transfer::send_presets(connection, ids))
}

/// Reads the presets that came with archives, `ImportResult::presets`, as one plan.
pub fn arknights_read_pack_presets(found: &[PackPresets]) -> Result<ImportPlan> {
    operation_log::run("arknights:open-presets", (), || {
        let mut plan = ImportPlan::default();
        for presets in found {
            plan.presets.extend(preset_exchange::import_document(&presets.document)?.presets);
        }
        Ok(plan)
    })
}

/// The folder new downloads are noticed in.
pub fn arknights_watch_folder() -> Option<PathBuf> {
    watch_folder::folder()
}

/// Asks for the folder to watch. None when the user changed nothing.
pub fn arknights_choose_watch_folder() -> Result<Option<PathBuf>> {
    let options = PickOptions {
        title: t!("desktop.ark.watch.choose"),
        default_path: watch_folder::folder(),
        ..Default::default()
    };
    let Some(folder) = dialogs::pick_folder(&options) else { return Ok(None) };
    operation_log::run("settings:arknights-watch-folder", json!({ "path": folder }), || {
        watch_folder::choose(Some(&folder))
    })?;
    Ok(Some(folder))
}

/// Stops noticing new downloads.
pub fn arknights_clear_watch_folder() -> Result<()> {
    operation_log::run("settings:arknights-watch-folder", (), || watch_folder::choose(None))
}
