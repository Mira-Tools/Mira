//! The versions of the library as one list: facts, removal, recent switches, export.

use crate::{
    dialogs::{self, FileFilter, PickOptions},
    games::arknights::{export, facts, history, layout::ModName, live_edit, placement, removal, sets, thumbnails},
    prelude::*,
};

pub use crate::games::arknights::{
    export::{Base, Exported, Recipient},
    facts::{AllFacts, Edit, Facts},
    history::{HISTORY_CHANGED, PointInfo, Reason, Step},
    live_edit::{LIVE_EDIT_CHANGED, LiveEdit},
    removal::Removed,
    sets::{LeftOut, Switched},
};

/// Tags, times, sizes and the like of every version, or of those of one character.
pub fn arknights_facts(character_name: Option<&str>, cancel: &CancelToken) -> Result<AllFacts> {
    operation_log::run("arknights:facts", (), || facts::read(character_name, cancel))
}

/// Changes tags, notes, author or source page of versions.
pub fn arknights_edit_versions(names: &[ModName], edit: &Edit) -> Result<()> {
    operation_log::run("arknights:edit-versions", names.first(), || facts::edit(names, edit))
}

pub fn arknights_pin_versions(names: &[ModName], pinned: bool) -> Result<()> {
    operation_log::run("arknights:pin-versions", names.first(), || facts::pin(names, pinned))
}

/// Gives up the cover the user chose for a version. Its own is drawn again.
pub fn arknights_draw_cover(version: &ModName) -> Result<()> {
    operation_log::run("arknights:draw-cover", version, || thumbnails::redraw(version))
}

/// Uses versions and switches others off in one step. What is in their way makes room.
pub fn arknights_switch_versions(r#use: Vec<ModName>, release: Vec<ModName>) -> Result<Switched> {
    operation_log::run("arknights:use-versions", (), || sets::switch(r#use, release))
}

/// Moves versions to the recycle bin in one step.
pub fn arknights_remove_versions(names: &[ModName]) -> Result<Removed> {
    operation_log::run("arknights:remove-versions", names, || removal::remove(names))
}

/// The switches that can be taken back, the last one first.
pub fn arknights_steps() -> Vec<Step> {
    history::steps()
}

/// The switch this session made last, for a message that offers the way back.
pub fn arknights_last_step() -> Option<String> {
    history::last()
}

/// Goes back to before a switch, with every later one.
pub fn arknights_undo(step: &str) -> Result<Switched> {
    operation_log::run("arknights:undo", step, || history::undo(step))
}

pub fn arknights_restore_points() -> Vec<PointInfo> {
    history::points()
}

/// Puts back what was in use when a day began.
pub fn arknights_restore(day: &str) -> Result<Switched> {
    operation_log::run("arknights:restore", day, || history::restore(day))
}

/// Asks where to, then writes versions, and presets that name them, into an archive. Nothing when
/// the dialog was closed.
pub fn arknights_export(names: &[ModName], presets: &[String], recipient: Recipient, title: &str) -> Result<Option<(PathBuf, Exported)>> {
    let options = PickOptions {
        title: t!("desktop.ark.export.title"),
        default_path: Some(format!("{}.zip", placement::safe_name(title, "Mod")).into()),
        filters: vec![FileFilter { name: "ZIP".into(), extensions: vec!["zip".into()] }],
    };
    let Some(target) = dialogs::save_file(&options) else { return Ok(None) };
    operation_log::observe("arknights:export", &json!({ "path": target }), || {
        export::export(names, presets, recipient, &target).map(|done| Some((target.clone(), done)))
    })
}

/// Asks for a folder and writes a part into a new one in it, for an author. Returns the new
/// folder, or nothing when the dialog was closed.
pub fn arknights_export_part(base: &Base, title: &str) -> Result<Option<PathBuf>> {
    let options = PickOptions { title: t!("desktop.ark.export.partTitle"), ..Default::default() };
    let Some(parent) = dialogs::pick_folder(&options) else { return Ok(None) };
    let name = placement::safe_name(title, "Mod");
    let names = std::iter::once(name.clone()).chain((2..).map(|number| format!("{name} ({number})")));
    let target = names.map(|name| parent.join(name)).find(|folder| !folder.exists());
    let Some(target) = target else { return Ok(None) };
    operation_log::observe("arknights:export-part", &json!({ "path": target }), || {
        export::export_part(base, &target).map(|_| Some(target.clone()))
    })
}

/// The folder whose changes go to the running game.
pub fn arknights_live_edit() -> Option<LiveEdit> {
    live_edit::current()
}

pub fn arknights_start_live_edit(folder: &Path, title: &str) -> Result<()> {
    operation_log::run("arknights:live-edit", json!({ "path": folder }), || live_edit::start(folder, title))
}

pub fn arknights_stop_live_edit() {
    live_edit::stop();
}
