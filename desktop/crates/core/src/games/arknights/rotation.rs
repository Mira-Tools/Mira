//! Versions that take turns: at every start of the game, after some hours, or by hand.
//!
//! A pool is about one or several parts. Each of its entries says what all of these parts show: a
//! version for some of them, the game's own for the rest. What the user picks by hand in between
//! stays until the next turn.

use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, PoisonError},
    time::Duration,
};

use chrono::{Datelike as _, NaiveDateTime, Timelike as _};
use uuid::Uuid;

use super::{
    filing,
    history::{self, Reason},
    identity::{Known, PartSet},
    layout::{self, ModName},
    runtime,
    service::{self, ReloadResult},
    sets::{self, LeftOut},
    upkeep::Moved,
};
use crate::{json_store, mods::store, prelude::*, presets::service as presets};

/// Hours of a day, `to` not included. They go on after midnight when `to` is not later than `from`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hours {
    pub from: u8,
    pub to: u8,
}

/// What the parts of a pool show on its turn.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Entry {
    pub id: String,
    /// One for each part that does not show the game's own. None at all for the game's own.
    pub versions: Vec<ModName>,
    /// Only then. Any time when missing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hours: Option<Hours>,
    /// Only on these days, 1 for Monday to 7 for Sunday. A night belongs to the day it began on.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub days: Vec<u8>,
}

impl Entry {
    pub fn new(versions: Vec<ModName>) -> Self {
        Self { id: Uuid::new_v4().to_string(), versions, ..Default::default() }
    }

    pub fn is_permitted(&self, now: NaiveDateTime) -> bool {
        let hour = now.hour() as u8;
        let mut day = now.weekday().number_from_monday() as u8;
        match self.hours {
            Some(Hours { from, to }) if from < to && !(from..to).contains(&hour) => return false,
            Some(Hours { from, to }) if from > to && hour < to => day = if day == 1 { 7 } else { day - 1 },
            Some(Hours { from, to }) if from > to && hour < from => return false,
            _ => {}
        }
        self.days.is_empty() || self.days.contains(&day)
    }

    pub fn is_permitted_now(&self) -> bool {
        self.is_permitted(chrono::Local::now().naive_local())
    }
}

/// When a pool takes its next entry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum When {
    /// At every start of the game.
    #[default]
    Start,
    Every { hours: u32 },
    /// Only when the user asks for it.
    Hand,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Pool {
    /// Empty for one that was not saved yet.
    pub id: String,
    pub name: String,
    pub on: bool,
    pub when: When,
    /// What it is about, by key.
    pub parts: Vec<String>,
    pub entries: Vec<Entry>,
    /// The entry of the last turn, and its time in milliseconds since 1970.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last: Option<String>,
    pub turned_at: i64,
}

/// What a pool shows since a turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Turn {
    pub pool: String,
    /// None for the game's own.
    pub versions: Vec<ModName>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Turned {
    pub turns: Vec<Turn>,
    pub left_out: Vec<LeftOut>,
    pub reload: ReloadResult,
    /// The versions are switched, but the running game did not take them.
    pub reload_error: Option<String>,
}

/// A version that is to take turns.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Addition {
    /// A new pool when missing.
    pub pool: Option<String>,
    pub version: ModName,
    pub part: String,
    /// With the versions of its package for other parts of the operator.
    pub together: bool,
}

/// Pools were added, changed, removed, or had a turn.
pub static POOLS_CHANGED: Topic<()> = Topic::new();

fn file() -> PathBuf {
    store::directory().join("arknights-rotation.json")
}

/// The file is changed by one thread at a time.
static CHANGES: Mutex<()> = Mutex::new(());

fn read() -> Vec<Pool> {
    let file = file();
    if !file.exists() {
        return Vec::new();
    }
    json_store::read(&file).unwrap_or_else(|error| {
        warn!("Arknights rotation: {error:#}");
        // The next save would write over what may still be repaired by hand.
        let _ = std::fs::copy(&file, file.with_extension("damaged.json"));
        Vec::new()
    })
}

fn change<R>(change: impl FnOnce(&mut Vec<Pool>) -> R) -> Result<R> {
    let result = {
        let _turn = CHANGES.lock().unwrap_or_else(PoisonError::into_inner);
        let before = read();
        let mut pools = before.clone();
        let result = change(&mut pools);
        if pools != before {
            std::fs::create_dir_all(store::directory())?;
            json_store::write_pretty(&file(), &pools)?;
        }
        result
    };
    POOLS_CHANGED.emit(());
    Ok(result)
}

pub fn pools() -> Vec<Pool> {
    read()
}

/// Saves a pool, a new one without an id. Returns it as it is saved.
pub fn save(mut pool: Pool) -> Result<Pool> {
    pool.name = pool.name.trim().chars().take(60).collect();
    ensure!(!pool.name.is_empty(), t!("desktop.ark.rotation.nameMissing"));
    if pool.id.is_empty() {
        pool.id = Uuid::new_v4().to_string();
    }
    if let When::Every { hours } = &mut pool.when {
        *hours = (*hours).clamp(1, 24 * 30);
    }
    for entry in pool.entries.iter_mut().filter(|entry| entry.id.is_empty()) {
        entry.id = Uuid::new_v4().to_string();
    }
    let saved = pool.clone();
    change(|pools| match pools.iter_mut().find(|known| known.id == pool.id) {
        // A turn may have come while the page was open.
        Some(known) => *known = Pool { last: known.last.take(), turned_at: known.turned_at, ..pool },
        None => pools.push(Pool { turned_at: now(), ..pool }),
    })?;
    start();
    Ok(saved)
}

pub fn remove(id: &str) -> Result<()> {
    change(|pools| pools.retain(|pool| pool.id != id))?;
    start();
    Ok(())
}

/// Versions that were renamed or moved keep their turns.
pub(super) fn follow(moves: &[Moved]) -> Result<()> {
    let names: HashMap<&ModName, &ModName> = moves.iter().map(|moved| (&moved.from, &moved.to)).collect();
    let is_known = |pool: &Pool| pool.entries.iter().flat_map(|entry| &entry.versions).any(|name| names.contains_key(name));
    if !read().iter().any(is_known) {
        return Ok(());
    }
    change(|pools| {
        for name in pools.iter_mut().flat_map(|pool| &mut pool.entries).flat_map(|entry| &mut entry.versions) {
            if let Some(to) = names.get(name) {
                *name = (*to).clone();
            }
        }
    })
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// The library as turns look at it.
struct Shelf(HashMap<ModName, Known>);

impl Shelf {
    fn read() -> Result<Self> {
        let versions = presets::arknights_versions()?.into_iter();
        Ok(Self(versions.map(|((character, name), known)| (ModName::new(character, name), known)).collect()))
    }

    /// The versions in use of the parts of a pool.
    fn used(&self, pool: &Pool) -> HashSet<&ModName> {
        let parts: PartSet = pool.parts.iter().collect();
        self.0.iter().filter(|(_, known)| known.enabled && parts.has(&known.part)).map(|(name, _)| name).collect()
    }

    /// The entry a pool shows now, whoever switched it.
    fn shown<'a>(&self, pool: &'a Pool) -> Option<&'a Entry> {
        let used = self.used(pool);
        pool.entries.iter().find(|entry| entry.versions.len() == used.len() && entry.versions.iter().all(|name| used.contains(name)))
    }
}

/// The next entry: any that may be used now and is complete, but not the one before unless there is
/// no other. `choose` picks one of so many.
fn pick<'a>(
    pool: &'a Pool,
    before: Option<&str>,
    exists: impl Fn(&ModName) -> bool,
    now: NaiveDateTime,
    choose: impl FnOnce(usize) -> usize,
) -> Option<&'a Entry> {
    let usable = |entry: &&Entry| entry.is_permitted(now) && entry.versions.iter().all(&exists);
    let usable: Vec<_> = pool.entries.iter().filter(usable).collect();
    let others: Vec<_> = usable.iter().filter(|entry| Some(entry.id.as_str()) != before).copied().collect();
    if others.is_empty() { usable.first().copied() } else { others.get(choose(others.len())).copied() }
}

/// Gives each of these pools its next entry, all in one step.
fn turn(pools: &[Pool]) -> Result<Turned> {
    let shelf = Shelf::read()?;
    let time = chrono::Local::now().naive_local();
    let mut picked = Vec::new();
    for pool in pools {
        let before = shelf.shown(pool).map(|entry| entry.id.as_str()).or(pool.last.as_deref());
        let choose = |count| rand::random_range(0..count);
        if let Some(entry) = pick(pool, before, |name| shelf.0.contains_key(name), time, choose) {
            picked.push((pool, entry));
        }
    }
    let wanted: HashSet<&ModName> = picked.iter().flat_map(|(_, entry)| &entry.versions).collect();
    let own = |name: &ModName| shelf.0[name].name.clone();
    let r#use = wanted.iter().filter(|name| !shelf.0[**name].enabled).map(|name| own(name)).collect();
    let leaving: HashSet<_> = picked.iter().flat_map(|(pool, _)| shelf.used(pool)).collect();
    let release = leaving.difference(&wanted).map(|name| own(name)).collect();
    let done = history::because(Reason::Rotation, || sets::switch(r#use, release))?;
    let last: HashMap<&str, &str> = picked.iter().map(|(pool, entry)| (pool.id.as_str(), entry.id.as_str())).collect();
    change(|saved| {
        // One without anything to show now waits as long as after a turn.
        for pool in saved.iter_mut().filter(|pool| pools.iter().any(|asked| asked.id == pool.id)) {
            pool.turned_at = now();
            if let Some(entry) = last.get(pool.id.as_str()) {
                pool.last = Some((*entry).to_owned());
            }
        }
    })?;
    let turns = picked.iter().map(|(pool, entry)| Turn { pool: pool.name.clone(), versions: entry.versions.clone() });
    Ok(Turned { turns: turns.collect(), left_out: done.left_out, reload: done.reload, reload_error: done.reload_error })
}

/// Gives a pool its next entry, or every pool that is on.
pub fn next(id: Option<&str>) -> Result<Turned> {
    let wanted = |pool: &Pool| id.map_or(pool.on, |id| pool.id == id);
    let pools: Vec<_> = read().into_iter().filter(wanted).collect();
    ensure!(!pools.is_empty(), t!("desktop.ark.rotation.nothing"));
    let done = turn(&pools)?;
    ensure!(!done.turns.is_empty(), t!("desktop.ark.rotation.noneNow"));
    Ok(done)
}

/// Whether the time of a pool has come: its hours are over, or its entry may not be used any more
/// while another one may.
fn is_due(pool: &Pool, time: i64, local: NaiveDateTime) -> bool {
    /// A turn that found nothing complete is not tried again at once.
    const PAUSE: i64 = 5 * 60_000;
    let When::Every { hours } = pool.when else { return false };
    let passed = (time - pool.turned_at).abs();
    let shown = pool.entries.iter().find(|entry| Some(&entry.id) == pool.last.as_ref());
    let ended = shown.is_some_and(|entry| !entry.is_permitted(local)) && pool.entries.iter().any(|entry| entry.is_permitted(local));
    pool.on && (ended && passed >= PAUSE || passed >= i64::from(hours) * 3_600_000)
}

/// Before the library is looked at for a start of the game. What goes wrong never stops the start.
pub(super) fn before_launch() {
    let (time, local) = (now(), chrono::Local::now().naive_local());
    let wanted = |pool: &Pool| pool.on && (pool.when == When::Start || is_due(pool, time, local));
    let pools: Vec<_> = read().into_iter().filter(wanted).collect();
    if pools.is_empty() || runtime::is_running() || !layout::is_current(&service::paths().library) {
        return;
    }
    match turn(&pools) {
        Ok(done) => done.left_out.iter().for_each(|other| warn!("Arknights rotation: {}: {}", other.version.id(), other.reason)),
        Err(error) => warn!("Arknights rotation: {error:#}"),
    }
}

fn tick() {
    let (time, local) = (now(), chrono::Local::now().naive_local());
    let due: Vec<_> = read().into_iter().filter(|pool| is_due(pool, time, local)).collect();
    // Whatever is going on ends, and a minute later it is asked again.
    if due.is_empty() || service::is_busy() || !layout::is_current(&service::paths().library) {
        return;
    }
    if let Err(error) = turn(&due) {
        warn!("Arknights rotation: {error:#}");
    }
}

/// Watches the time while a pool changes after some hours. Hours that passed while the manager was
/// closed count.
pub fn start() {
    static CLOCK: Mutex<Option<task::Timer>> = Mutex::new(None);
    let is_needed = read().iter().any(|pool| pool.on && matches!(pool.when, When::Every { .. }));
    let mut clock = CLOCK.lock().unwrap_or_else(PoisonError::into_inner);
    if !is_needed {
        *clock = None;
    } else if clock.is_none() {
        *clock = Some(task::Timer::every("arknights-rotation", Duration::from_secs(60), tick));
    }
}

/// Versions of the same package for other parts of the same operator, one for each part.
fn companions_of(version: &ModName, shelf: &Shelf) -> Vec<ModName> {
    let package = |known: &Known| {
        let origin: Map<String, Value> = store::json(&store::owner(&known.folder), filing::ORIGIN)?;
        origin.get("source").and_then(Value::as_str).filter(|name| !name.is_empty()).map(str::to_owned)
    };
    let Some(known) = shelf.0.get(version).filter(|_| !layout::is_category_folder(&version.character_name)) else {
        return Vec::new();
    };
    let Some(own) = package(known) else { return Vec::new() };
    let others = shelf.0.iter().filter(|(name, other)| {
        name.character_name == version.character_name && !other.part.is_empty() && other.part != known.part
    });
    let mut others: Vec<_> = others.filter(|(_, other)| package(other).as_ref() == Some(&own)).collect();
    others.sort_by_key(|(name, _)| *name);
    let mut parts = HashSet::new();
    others.into_iter().filter(|(_, other)| parts.insert(&other.part)).map(|(name, _)| name.clone()).collect()
}

/// What could take turns together with a version.
pub fn companions(version: &ModName) -> Result<Vec<ModName>> {
    Ok(companions_of(version, &Shelf::read()?))
}

/// The name of a new pool: whose part it is about.
fn pool_name(version: &ModName, whole: bool) -> String {
    let part = layout::part_label(&version.mod_name);
    if whole || part.is_empty() { version.character_name.clone() } else { format!("{} · {part}", version.character_name) }
}

/// Lets a version take turns. Entries that are there take the versions of their own packages for
/// the parts that are new to the pool.
pub fn add(addition: &Addition) -> Result<Pool> {
    let shelf = Shelf::read()?;
    let Addition { version, part, .. } = addition;
    ensure!(shelf.0.contains_key(version), t!("arknights.errors.modMissing"));
    let others = if addition.together { companions_of(version, &shelf) } else { Vec::new() };
    let mut pool = match &addition.pool {
        Some(id) => read().into_iter().find(|pool| pool.id == *id).with_context(|| t!("desktop.ark.rotation.gone"))?,
        None => Pool { name: pool_name(version, !others.is_empty()), on: true, ..Default::default() },
    };
    let parts = std::iter::once(part).chain(others.iter().map(|name| &shelf.0[name].part)).cloned();
    let added: Vec<String> = parts.filter(|part| !pool.parts.contains(part)).collect();
    pool.parts.extend(added.iter().cloned());
    for entry in &mut pool.entries {
        let own: Vec<_> = entry.versions.iter().flat_map(|name| companions_of(name, &shelf)).collect();
        let fits = |name: &ModName| added.contains(&shelf.0[name].part) && !entry.versions.contains(name);
        let own: Vec<_> = own.into_iter().filter(fits).collect();
        entry.versions.extend(own);
    }
    let versions: Vec<_> = std::iter::once(version.clone()).chain(others).collect();
    match pool.entries.iter_mut().find(|entry| entry.versions.contains(version)) {
        Some(entry) => {
            let missing: Vec<_> = versions.into_iter().filter(|name| !entry.versions.contains(name)).collect();
            entry.versions.extend(missing);
        }
        None => pool.entries.push(Entry::new(versions)),
    }
    save(pool)
}

/// A new pool with every version of a part.
pub fn add_part(part: &str) -> Result<Pool> {
    let shelf = Shelf::read()?;
    let parts: PartSet = [part].into_iter().collect();
    let mut versions: Vec<_> = shelf.0.iter().filter(|(_, known)| parts.has(&known.part)).map(|(name, _)| name.clone()).collect();
    versions.sort();
    let name = versions.first().map(|first| pool_name(first, false)).with_context(|| t!("arknights.errors.modMissing"))?;
    let entries = versions.into_iter().map(|name| Entry::new(vec![name])).collect();
    save(Pool { name, on: true, parts: vec![part.to_owned()], entries, ..Default::default() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    /// An hour of a day in January 2027; the 1st is a Friday.
    fn at(day: u32, hour: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2027, 1, day).unwrap().and_hms_opt(hour, 30, 0).unwrap()
    }

    fn entry(id: &str) -> Entry {
        Entry { id: id.into(), versions: vec![ModName::new("干员", id)], ..Default::default() }
    }

    #[test]
    fn hours_go_on_after_midnight_and_belong_to_the_evening() {
        let night = Entry { hours: Some(Hours { from: 22, to: 6 }), days: vec![5], ..entry("night") };
        let permitted = |entry: &Entry, times: &[(u32, u32)]| times.iter().map(|(day, hour)| entry.is_permitted(at(*day, *hour))).collect::<Vec<_>>();
        // Friday night, which ends on Saturday morning. Friday's own morning is part of Thursday's night.
        assert_eq!(permitted(&night, &[(1, 21), (1, 22), (2, 5), (2, 6), (1, 5), (2, 23)]), [false, true, true, false, false, false]);
        let day = Entry { hours: Some(Hours { from: 8, to: 12 }), ..entry("day") };
        assert_eq!(permitted(&day, &[(1, 7), (1, 8), (1, 11), (1, 12)]), [false, true, true, false]);
        let monday = Entry { hours: Some(Hours { from: 23, to: 1 }), days: vec![7], ..entry("sunday") };
        assert!(monday.is_permitted(at(4, 0)) && !monday.is_permitted(at(3, 0)));
        assert!(entry("always").is_permitted(at(1, 0)));
    }

    #[test]
    fn a_turn_never_repeats_and_skips_what_is_gone_or_not_permitted() {
        let morning = Entry { hours: Some(Hours { from: 6, to: 9 }), ..entry("morning") };
        let pool = Pool { entries: vec![entry("a"), entry("gone"), morning, entry("b"), Entry::default()], ..Default::default() };
        let there = |name: &ModName| name.mod_name != "gone";
        let next = |before: Option<&str>, hour, nth| pick(&pool, before, there, at(1, hour), |count| nth % count).map(|entry| entry.id.as_str());
        for nth in 0..6 {
            assert!(["b", ""].contains(&next(Some("a"), 12, nth).unwrap()));
        }
        assert_eq!(next(Some("a"), 7, 0), Some("morning"));
        // The one that is there is used again when there is no other.
        let single = Pool { entries: vec![entry("gone"), entry("a")], ..Default::default() };
        assert_eq!(pick(&single, Some("a"), there, at(1, 12), |_| 0).map(|entry| entry.id.as_str()), Some("a"));
        assert!(pick(&Pool::default(), None, there, at(1, 12), |_| 0).is_none());
    }

    #[test]
    fn a_pool_is_due_when_its_hours_passed_or_its_entry_ended() {
        let evening = Entry { hours: Some(Hours { from: 18, to: 23 }), ..entry("evening") };
        let pool = Pool { on: true, when: When::Every { hours: 6 }, entries: vec![evening, entry("a")], turned_at: 0, ..Default::default() };
        let hours = |count: i64| count * 3_600_000;
        assert!(!is_due(&pool, hours(5), at(1, 12)) && is_due(&pool, hours(6), at(1, 12)));
        let shown = Pool { last: Some("evening".into()), ..pool.clone() };
        assert!(is_due(&shown, hours(1), at(1, 23)) && !is_due(&shown, hours(1), at(1, 20)));
        assert!(!is_due(&Pool { on: false, ..pool.clone() }, hours(9), at(1, 12)));
        assert!(!is_due(&Pool { when: When::Start, ..pool }, hours(9), at(1, 12)));
    }
}
