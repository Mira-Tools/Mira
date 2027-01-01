//! Presets to and from the phone, in the form both managers share.

use super::{
    super::preset_exchange::{self, ImportPlan},
    client::Connection,
};
use crate::prelude::*;

/// The phone's presets with what this library has of them. Nothing is saved yet.
pub(super) fn receive(connection: &Connection) -> Result<ImportPlan> {
    let document = connection.presets()?;
    let value: Value = serde_json::from_str(&document)?;
    ensure!(value["presets"].as_array().is_some_and(|presets| !presets.is_empty()), t!("desktop.ark.transfer.noPresets"));
    preset_exchange::import_document(&document)
}

pub(super) fn send(connection: &Connection, ids: &[String]) -> Result<usize> {
    connection.send_presets(&preset_exchange::document(ids)?)
}
