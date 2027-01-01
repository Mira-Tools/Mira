//! The last switches with the way back, and one restore point for each day.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    fs,
    sync::{Mutex, PoisonError},
};

use uuid::Uuid;

use super::{
    layout::{self, ModName},
    service,
    sets::{self, Switched},
    upkeep::{self, Moved},
};
use crate::{
    json_store,
    mods::store::{self, StoreValue},
    prelude::*,
};

/// When a version was last taken into use, in milliseconds since 1970.
pub const USED: &str = "arknights-used";
/// Steps that can be taken back.
const STEPS: usize = 20;
/// Days that have a restore point.
const DAYS: usize = 14;

/// A step was added or taken back.
pub static HISTORY_CHANGED: Topic<()> = Topic::new();

/// What switched the versions of a step.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "name")]
pub enum Reason {
    /// A click on a version, a part or a selection.
    #[default]
    Choice,
    Preset(String),
    Rotation,
    /// A key pressed in the game.
    Hotkey,
    Pause,
    Removal,
    Undo,
    Restore,
    /// Written by a later version.
    #[serde(other)]
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    #[serde(flatten)]
    pub name: ModName,
    /// How it is since the step.
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub id: String,
    /// Milliseconds since 1970.
    pub at: i64,
    #[serde(default)]
    pub reason: Reason,
    pub changes: Vec<Change>,
}

/// The versions that were in use when a day's first switch came.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestorePoint {
    pub at: i64,
    pub enabled: Vec<ModName>,
}

/// A restore point by its day, `2027-01-01`, without what it holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PointInfo {
    pub day: String,
    pub at: i64,
    pub count: usize,
}

thread_local! {
    static REASON: RefCell<Reason> = const { RefCell::new(Reason::Choice) };
}

/// Says why whatever `work` switches is switched.
pub fn because<R>(reason: Reason, work: impl FnOnce() -> R) -> R {
    struct Before(Option<Reason>);
    impl Drop for Before {
        fn drop(&mut self) {
            REASON.set(self.0.take().unwrap_or_default());
        }
    }
    let _before = Before(Some(REASON.replace(reason)));
    work()
}

fn folder() -> PathBuf {
    store::directory().join("arknights-history")
}

fn steps_file() -> PathBuf {
    folder().join("steps.json")
}

fn point_file(day: &str) -> PathBuf {
    folder().join(format!("{day}.json"))
}

/// The files are changed by one thread at a time.
static CHANGES: Mutex<()> = Mutex::new(());
/// The last step of this session. Apart from [`CHANGES`], which is held while the disk is waited for.
static LAST: Mutex<Option<String>> = Mutex::new(None);

/// The step this session made last. It is at hand, so that a message can offer the way back.
pub fn last() -> Option<String> {
    LAST.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

fn read_steps() -> Vec<Step> {
    let file = steps_file();
    if file.exists() { json_store::read(&file).unwrap_or_default() } else { Vec::new() }
}

/// The steps that can be taken back, the last one first.
pub fn steps() -> Vec<Step> {
    let mut steps = read_steps();
    steps.reverse();
    steps
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Notes a switch that was carried out. It must never make the switch fail.
pub(super) fn record(changes: Vec<Change>) {
    if changes.is_empty() {
        return;
    }
    {
        let _turn = CHANGES.lock().unwrap_or_else(PoisonError::into_inner);
        let step = write_down(changes).inspect_err(|error| warn!("Arknights history: {error:#}")).ok();
        *LAST.lock().unwrap_or_else(PoisonError::into_inner) = step;
    }
    HISTORY_CHANGED.emit(());
}

fn write_down(changes: Vec<Change>) -> Result<String> {
    keep_point(&changes)?;
    let library = service::paths().library;
    let at = now();
    store::transaction(|| {
        for change in &changes {
            let root = layout::character_root(&library, &change.name.character_name);
            let owner = store::owner(&layout::folder_path(&root, &change.name.mod_name));
            if change.enabled {
                store::set(&owner, USED, at as f64)?;
            }
            // The user decided about it now.
            store::set(&owner, upkeep::DISPLACED, StoreValue::Null)?;
        }
        Ok(())
    })?;
    let mut steps = read_steps();
    let id = Uuid::new_v4().to_string();
    steps.push(Step { id: id.clone(), at, reason: REASON.with_borrow(Clone::clone), changes });
    let excess = steps.len().saturating_sub(STEPS);
    steps.drain(..excess);
    fs::create_dir_all(folder())?;
    json_store::write_pretty(&steps_file(), &steps)?;
    Ok(id)
}

fn enabled_now() -> Result<HashSet<ModName>> {
    let library = service::paths().library;
    let versions = layout::all_versions(&library)?;
    let enabled = versions.iter().filter(|version| version.enabled);
    Ok(enabled.filter_map(|version| Some(layout::identify(&library, &version.path)?.name)).collect())
}

/// Before the first switch of a day what was in use is kept.
fn keep_point(changes: &[Change]) -> Result<()> {
    let file = point_file(&chrono::Local::now().format("%Y-%m-%d").to_string());
    if file.exists() {
        return Ok(());
    }
    let mut enabled = enabled_now()?;
    for change in changes {
        if change.enabled {
            enabled.remove(&change.name);
        } else {
            enabled.insert(change.name.clone());
        }
    }
    let mut enabled: Vec<_> = enabled.into_iter().collect();
    enabled.sort();
    fs::create_dir_all(folder())?;
    json_store::write_pretty(&file, &RestorePoint { at: now(), enabled })?;
    for old in days().into_iter().skip(DAYS) {
        let _ = fs::remove_file(point_file(&old));
    }
    Ok(())
}

/// The days that have a restore point, the last one first.
fn days() -> Vec<String> {
    let files = fs::read_dir(folder()).into_iter().flatten().flatten();
    let names = files.filter_map(|file| file.file_name().into_string().ok()?.strip_suffix(".json").map(str::to_owned));
    let mut days: Vec<_> = names.filter(|name| name != "steps").collect();
    days.sort_by(|left, right| right.cmp(left));
    days
}

pub fn points() -> Vec<PointInfo> {
    let read = |day: String| {
        let point: RestorePoint = json_store::read(&point_file(&day)).ok()?;
        Some(PointInfo { at: point.at, count: point.enabled.len(), day })
    };
    days().into_iter().filter_map(read).collect()
}

/// Goes back to before a step. The steps after it are taken back with it.
pub fn undo(id: &str) -> Result<Switched> {
    let steps = read_steps();
    let gone = || crate::error::anyhow!(t!("desktop.ark.history.gone"));
    let at = steps.iter().position(|step| step.id == id).ok_or_else(gone)?;
    // The first step that touched a version says how it was before all of them.
    let mut before: HashMap<&ModName, bool> = HashMap::new();
    for change in steps[at..].iter().flat_map(|step| &step.changes) {
        before.entry(&change.name).or_insert(!change.enabled);
    }
    let now = enabled_now()?;
    let switch = |enabled: bool| {
        let names = before.iter().filter(|(name, before)| **before == enabled && now.contains(**name) != enabled);
        let mut names: Vec<_> = names.map(|(name, _)| (*name).clone()).collect();
        names.sort();
        names
    };
    let undone: HashSet<String> = steps[at..].iter().map(|step| step.id.clone()).collect();
    let done = because(Reason::Undo, || sets::switch(existing(switch(true))?, existing(switch(false))?))?;
    forget(&undone)?;
    Ok(done)
}

fn forget(ids: &HashSet<String>) -> Result<()> {
    {
        let _turn = CHANGES.lock().unwrap_or_else(PoisonError::into_inner);
        let mut steps = read_steps();
        steps.retain(|step| !ids.contains(&step.id));
        json_store::write_pretty(&steps_file(), &steps)?;
    }
    HISTORY_CHANGED.emit(());
    Ok(())
}

/// Those that are still in the library.
fn existing(names: Vec<ModName>) -> Result<Vec<ModName>> {
    let library = service::paths().library;
    let is_there = |name: &ModName| {
        layout::resolve_mod(&layout::character_root(&library, &name.character_name), &name.mod_name).is_some()
    };
    Ok(names.into_iter().filter(is_there).collect())
}

/// Puts back what was in use before the first switch of a day.
pub fn restore(day: &str) -> Result<Switched> {
    let known = days().into_iter().any(|known| known == day);
    ensure!(known, t!("desktop.ark.history.gone"));
    let point: RestorePoint = json_store::read(&point_file(day))?;
    let wanted: HashSet<ModName> = existing(point.enabled)?.into_iter().collect();
    let now = enabled_now()?;
    let sorted = |names: std::collections::hash_set::Difference<'_, ModName, _>| {
        let mut names: Vec<ModName> = names.cloned().collect();
        names.sort();
        names
    };
    because(Reason::Restore, || sets::switch(sorted(wanted.difference(&now)), sorted(now.difference(&wanted))))
}

/// Versions that were renamed or moved keep their steps and points.
pub(super) fn follow(moves: &[Moved]) -> Result<()> {
    let _turn = CHANGES.lock().unwrap_or_else(PoisonError::into_inner);
    let names: HashMap<&ModName, &ModName> = moves.iter().map(|moved| (&moved.from, &moved.to)).collect();
    let rename = |name: &mut ModName| {
        let to = names.get(name);
        if let Some(to) = to {
            *name = (*to).clone();
        }
        to.is_some()
    };
    let mut steps = read_steps();
    let renamed = steps.iter_mut().flat_map(|step| &mut step.changes).filter_map(|it| rename(&mut it.name).then_some(()));
    if renamed.count() > 0 {
        json_store::write_pretty(&steps_file(), &steps)?;
    }
    for day in days() {
        let Ok(mut point) = json_store::read::<RestorePoint>(&point_file(&day)) else { continue };
        if point.enabled.iter_mut().filter_map(|name| rename(name).then_some(())).count() > 0 {
            json_store::write_pretty(&point_file(&day), &point)?;
        }
    }
    Ok(())
}
