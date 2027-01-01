//! Switching versions. A request renames its folders in one go, all or none, and the pages show
//! that at once. The running game follows in a patch it shares with whatever was switched
//! meanwhile. When it cannot, the folders go back and the pages show that too.

use std::{
    collections::{HashMap, HashSet},
    io,
    time::Duration,
};

use super::{
    super::{
        GAME,
        files::{self, file_name, is_disabled, strip_disabled},
        filing, history,
        layout::{self, ModName},
        plan::threads,
        reload::{self, Concern, Progress},
        runtime, settings_migration,
        upkeep::{self, Activation, Moved},
        voices,
    },
    LeftOut, Paths, ReloadResult, Renamed, SwitchSet, SwitchedSet, SwitchedVersion, ToggleOutcome, ToggleRequest,
    UseOutcome, UsePart, UseVersions,
    enabled::{self, read_plan},
    importing::missing_targets,
    library::{paths, resolve_mod, tend},
    live,
    state::{self, Busy},
};
use crate::{
    characters::{directories, hidden},
    desktop::notifications::{self, ALL_CHARACTERS, ChangeReason, ModsChanged},
    mods::{conflicts, metadata, store},
    prelude::*,
    support::{
        js,
        logger::{self, Area, Level},
    },
};

/// The game came to a patch that was still [`ReloadResult::waiting`] when a switch was answered.
pub static PATCH_SHOWN: Topic<ReloadResult> = Topic::new();

/// With more versions than this the pages read everything again instead of one character each.
const EACH: usize = 20;

/// A version whose folder was renamed for a switch.
#[derive(Clone, Debug)]
pub(super) struct Staged {
    pub name: ModName,
    pub enable: bool,
    pub current: PathBuf,
    pub target: PathBuf,
}

/// What became of the running game.
#[derive(Clone, Debug, Default)]
struct Reload {
    done: ReloadResult,
    /// The Mods are switched but the game did not take them.
    error: Option<String>,
}

/// Finds the folders of Mods by name. Many names share one look at the library.
struct Finder {
    known: Option<HashMap<String, PathBuf>>,
}

impl Finder {
    fn new(library: &Path, names: usize) -> Result<Self> {
        const FEW: usize = 6;
        if names <= FEW {
            return Ok(Self { known: None });
        }
        let inventory = directories::read_character_inventory(library, GAME)?;
        let mut known = HashMap::new();
        for character in &inventory.entries {
            let mods = inventory.listings.get(&character.root).map(|own| own.mods.as_slice()).unwrap_or_default();
            known.extend(mods.iter().map(|own| {
                (ModName::new(&character.display_name, &own.mod_name).id(), own.path.clone())
            }));
        }
        Ok(Self { known: Some(known) })
    }

    fn find(&self, name: &ModName) -> Result<PathBuf> {
        match self.known.as_ref().and_then(|known| known.get(&name.id())) {
            Some(path) => Ok(path.clone()),
            // Also by another name of the character.
            None => resolve_mod(&name.character_name, &name.mod_name),
        }
    }

    fn follow(&mut self, staged: &[Staged]) {
        for item in staged {
            if let Some(known) = &mut self.known {
                known.insert(item.name.id(), item.target.clone());
            }
        }
    }
}

/// Renames folders, all or none.
fn stage(library: &Path, switches: &[(PathBuf, bool)]) -> Result<Vec<Staged>> {
    let mut staged = Vec::new();
    let mut shown: HashMap<String, String> = HashMap::new();
    let mut one = |directory: &Path, enable: bool| -> Result<Option<Staged>> {
        let target = filing::rename(directory, enable)?;
        if target == directory {
            return Ok(None);
        }
        let ModName { character_name, mod_name } =
            layout::identify(library, &target).with_context(|| t!("arknights.errors.invalidPath"))?.name;
        let character = shown.entry(character_name).or_insert_with_key(|name| {
            directories::resolve_character_folder(name, GAME).map_or_else(|| name.clone(), |entry| entry.display_name)
        });
        Ok(Some(Staged { name: ModName::new(&*character, mod_name), enable, current: directory.to_path_buf(), target }))
    };
    for (directory, enable) in switches {
        match one(directory, *enable) {
            Ok(item) => staged.extend(item),
            Err(error) => {
                undo(&staged);
                return Err(error);
            }
        }
    }
    Ok(staged)
}

pub(super) fn undo(staged: &[Staged]) {
    for item in staged.iter().rev() {
        if let Err(error) = files::rename_directory(&item.target, &item.current) {
            log::error!("Arknights library: {error:#}");
        }
    }
}

/// Whether something has a file of the folder open.
fn is_locked(error: &Error) -> bool {
    let code = error.chain().find_map(|cause| cause.downcast_ref::<io::Error>()?.raw_os_error());
    matches!(code, Some(5 | 32 | 33))
}

/// How a request treats the running game.
#[derive(Clone, Copy)]
struct Handling {
    live: bool,
    /// The folders go back when the game does not take the switch.
    take_back: bool,
    /// The pages are told. A caller that does it itself says no.
    announce: bool,
}

/// Renames what `choose` picks, while nobody else works on the library, and gives it to the
/// running game. `choose` may be asked again.
fn switch<T>(
    handling: Handling,
    choose: impl Fn(&Paths) -> Result<(Vec<(PathBuf, bool)>, T)>,
) -> Result<(Vec<Staged>, Reload, T)> {
    let mut attempts = 0;
    let (staged, ticket, found) = loop {
        let held = Busy::turn()?;
        let places = paths();
        let (switches, found) = choose(&places)?;
        let staged = match stage(&places.library, &switches) {
            // The tools read these very folders for a patch. It is a matter of a moment.
            Err(error) if attempts < 5 && live::is_running() && is_locked(&error) => {
                attempts += 1;
                drop(held);
                live::wait_for_patch();
                continue;
            }
            staged => staged?,
        };
        if staged.is_empty() {
            return Ok((staged, Reload::default(), found));
        }
        let concern = enabled::follow(&staged).inspect_err(|_| undo(&staged))?;
        let ticket = enter(&staged, concern, handling, &held);
        break (staged, ticket, found);
    };
    record(&staged);
    if handling.announce {
        announce(&staged);
    }
    let reload = match ticket.map(answer) {
        None => Reload::default(),
        Some(Ok(done)) => Reload { done, error: None },
        Some(Err(error)) => {
            let details = json!({ "game": GAME, "mods": staged.len(), "error": format!("{error:#}") });
            logger::event(Area::Mod, Level::Warn, t!("desktop.arknights.notTaken"), details);
            if handling.take_back {
                if handling.announce {
                    announce(&staged);
                }
                return Err(error);
            }
            Reload { error: Some(error.to_string()), ..Reload::default() }
        }
    };
    history::record(switched(&staged));
    Ok((staged, reload, found))
}

/// How each version is after all the switches of a request, by its folder's name.
fn switched(staged: &[Staged]) -> Vec<history::Change> {
    let library = paths().library;
    let mut changes: Vec<history::Change> = Vec::new();
    for item in staged {
        let Some(found) = layout::identify(&library, &item.target) else { continue };
        changes.retain(|change| change.name != found.name);
        changes.push(history::Change { name: found.name, enabled: item.enable });
    }
    changes
}

/// A place in the queue of the running game, if there is one.
fn enter(staged: &[Staged], concern: Concern, handling: Handling, held: &Busy) -> Option<u64> {
    let running = handling.live && runtime::process().ok().flatten().is_some();
    running.then(|| live::enter(staged.to_vec(), concern, handling.take_back, held))
}

fn answer(ticket: u64) -> Result<ReloadResult> {
    let handed = live::wait(ticket)?;
    let Some(sent) = handed.sent else { return Ok(handed.result) };
    Ok(match reload::settled(&sent, Duration::from_secs(3)) {
        Progress::Shown { refresh } => ReloadResult { refresh_required: refresh, ..handed.result },
        Progress::Waiting => {
            let result = ReloadResult { waiting: true, ..handed.result };
            watch(sent, result.clone());
            result
        }
    })
}

/// Stays with a patch the game has not come to, and tells when it has.
fn watch(sent: (u32, PathBuf), result: ReloadResult) {
    task::detach("arknights-patch", move || {
        let refresh = match reload::settled(&sent, Duration::from_secs(10 * 60)) {
            Progress::Shown { refresh } => refresh,
            Progress::Waiting => false,
        };
        PATCH_SHOWN.emit(ReloadResult { waiting: false, refresh_required: refresh, ..result });
    });
}

fn record(staged: &[Staged]) {
    let mut characters = HashSet::new();
    for Staged { name: ModName { character_name, mod_name }, enable, current, target } in staged {
        if characters.insert(character_name) {
            conflicts::clear_conflict_cache(Some(character_name), GAME);
        }
        let title = format!("{} · {character_name} / {mod_name}", if *enable { "ON" } else { "OFF" });
        logger::event(Area::Mod, Level::Info, title, json!({ "game": GAME, "from": current, "path": target }));
    }
}

/// Tells pages which versions are different. Many at once make them read everything again.
fn announce(staged: &[Staged]) {
    if staged.len() > EACH {
        return notifications::notify_mods_changed(ModsChanged {
            full_refresh: true,
            resources_unchanged: true,
            ..ModsChanged::of(GAME, ALL_CHARACTERS)
        });
    }
    for item in staged {
        notifications::notify_character_list_changed(ModsChanged {
            mod_name: Some(item.name.mod_name.clone()),
            reason: ChangeReason::Toggle,
            resources_unchanged: true,
            ..ModsChanged::of(GAME, &item.name.character_name)
        });
    }
}

/// What a single switch renames: a preset or a queued switch uses the same rule for conflicts as
/// the picker of a page.
fn toggled(places: &Paths, finder: &Finder, toggle: &ToggleRequest) -> Result<Vec<(PathBuf, bool)>> {
    let current = finder.find(&toggle.name())?;
    let mut switches = Vec::new();
    if toggle.enable && is_disabled(&file_name(&current)) {
        hidden::assert_character_visible(&toggle.character_name, GAME)?;
        check_usable(places, &current)?;
        switches.extend(upkeep::rivals(&places.library, &current)?.into_iter().map(|directory| (directory, false)));
    }
    switches.push((current, toggle.enable));
    Ok(switches)
}

pub(super) fn check_usable(places: &Paths, folder: &Path) -> Result<()> {
    files::assert_loadable(folder, None)?;
    ensure!(missing_targets(places, &[folder]).is_empty(), t!("desktop.arknights.targetMissing"));
    Ok(())
}

/// The versions of the same character that were switched off to make room.
fn displaced<'a>(staged: impl Iterator<Item = &'a Staged>, toggle: &ToggleRequest) -> Vec<String> {
    let made_room = |item: &&Staged| {
        !item.enable && item.name.mod_name != toggle.mod_name && item.name.character_name == toggle.character_name
    };
    staged.filter(made_room).map(|item| item.name.mod_name.clone()).collect()
}

/// What to say about one request, from the folders it renamed.
fn outcome(staged: &[Staged], reload: &Reload, toggle: &ToggleRequest) -> ToggleOutcome {
    if staged.is_empty() {
        return ToggleOutcome { already_in_state: true, ..ToggleOutcome::default() };
    }
    ToggleOutcome {
        already_in_state: false,
        auto_reloaded: reload.done.auto_reloaded,
        refresh_required: reload.done.refresh_required,
        next_start: reload.done.next_start,
        bundle_count: reload.done.bundle_count,
        reload_error: reload.error.clone(),
        displaced: displaced(staged.iter(), toggle),
    }
}

/// Switches one Mod and announces it.
pub fn toggle_mod(toggle: &ToggleRequest) -> Result<ToggleOutcome> {
    let handling = Handling { live: toggle.auto_reload, take_back: false, announce: true };
    let choose = |places: &Paths| Ok((toggled(places, &Finder { known: None }, toggle)?, ()));
    let (staged, reload, ()) = switch(handling, choose)?;
    Ok(outcome(&staged, &reload, toggle))
}

/// Several switches with one patch for the running game. Nothing happens before it is committed.
#[derive(Default)]
pub struct ToggleBatch {
    requests: Vec<ToggleRequest>,
}

pub struct BatchOutcome {
    /// In the order of [`ToggleBatch::stage`].
    pub results: Vec<Result<ToggleOutcome>>,
    /// The versions that were switched, with those that made room. The caller announces them.
    pub changed: Vec<ModName>,
}

impl ToggleBatch {
    /// Returns the position of the result.
    pub fn stage(&mut self, request: ToggleRequest) -> usize {
        self.requests.push(request);
        self.requests.len() - 1
    }

    /// A request that fails does not stop the others.
    pub fn commit(self) -> BatchOutcome {
        let refuse = |error: &Error| Error::msg(format!("{error:#}"));
        let done = self.rename();
        let (results, reload) = match &done {
            Ok((results, reload)) => (results, reload),
            Err(error) => {
                let results = self.requests.iter().map(|_| Err(refuse(error))).collect();
                return BatchOutcome { results, changed: Vec::new() };
            }
        };
        let answers = self.requests.iter().zip(results).map(|(request, result)| match result {
            Ok(staged) => Ok(outcome(staged, reload, request)),
            Err(error) => Err(refuse(error)),
        });
        let changed = results.iter().flatten().flatten().map(|item| item.name.clone()).collect();
        BatchOutcome { results: answers.collect(), changed }
    }

    fn rename(&self) -> Result<(Vec<Result<Vec<Staged>>>, Reload)> {
        // One after the other: a later request sees what an earlier one switched.
        live::wait_for_patch();
        let held = Busy::turn()?;
        let places = paths();
        let mut finder = Finder::new(&places.library, self.requests.len())?;
        let mut results = Vec::new();
        for request in &self.requests {
            let result = toggled(&places, &finder, request).and_then(|switches| stage(&places.library, &switches));
            if let Ok(staged) = &result {
                finder.follow(staged);
            }
            results.push(result);
        }
        let staged: Vec<Staged> = results.iter().flatten().flatten().cloned().collect();
        if staged.is_empty() {
            return Ok((results, Reload::default()));
        }
        let concern = enabled::follow(&staged).inspect_err(|_| undo(&staged))?;
        let live = self.requests.iter().any(|request| request.auto_reload);
        let ticket = enter(&staged, concern, Handling { live, take_back: false, announce: false }, &held);
        drop(held);
        record(&staged);
        let reload = match ticket.map(answer) {
            None => Reload::default(),
            Some(Ok(done)) => Reload { done, error: None },
            Some(Err(error)) => Reload { error: Some(error.to_string()), ..Reload::default() },
        };
        history::record(switched(&staged));
        Ok((results, reload))
    }
}

/// Switches a set for a preset. What cannot be used is left out and only written down.
pub fn apply_preset_toggles(toggles: Vec<ToggleRequest>) -> Result<()> {
    let (on, off): (Vec<_>, Vec<_>) = toggles.into_iter().partition(|toggle| toggle.enable);
    let names = |toggles: Vec<ToggleRequest>| toggles.iter().map(ToggleRequest::name).collect();
    let done = switch_set(SwitchSet { r#use: names(on), release: names(off), ..Default::default() })?;
    for left in &done.left_out {
        warn!("Arknights preset: {}: {}", left.version.id(), left.reason);
    }
    done.reload_error.map_or(Ok(()), |error| Err(Error::msg(error)))
}

/// Switches many versions at once: what can be used is, and the rest is listed.
pub fn switch_set(set: SwitchSet) -> Result<SwitchedSet> {
    let handling = Handling { live: !set.later, take_back: false, announce: true };
    let (staged, reload, mut done) = switch(handling, |places| choose_set(places, &set))?;
    done.changed = staged.into_iter().map(|item| SwitchedVersion { name: item.name, enabled: item.enable }).collect();
    done.reload = reload.done;
    done.reload_error = reload.error;
    Ok(done)
}

fn choose_set(places: &Paths, set: &SwitchSet) -> Result<(Vec<(PathBuf, bool)>, SwitchedSet)> {
    let library = &places.library;
    let mut done = SwitchedSet::default();
    let finder = Finder::new(library, usize::MAX)?;
    let find = |names: &[ModName], missing: &mut Vec<ModName>| {
        let mut found = Vec::new();
        for name in names {
            match finder.find(name) {
                Ok(path) => found.push((name.clone(), path)),
                Err(_) => missing.push(name.clone()),
            }
        }
        found
    };
    let wanted = find(&set.r#use, &mut done.missing);
    let release = find(&set.release, &mut done.missing);
    // What is on already was read when it was switched on.
    let new: Vec<_> = wanted.iter().filter(|(_, path)| is_disabled(&file_name(path))).collect();
    let hidden = hidden::HiddenNames::of(GAME);
    let checks = new.iter().map(|(name, path)| {
        let hidden = hidden.contains(&name.character_name);
        move || {
            ensure!(!hidden, t!("backend.characters.hidden.characterHidden"));
            files::assert_loadable(path, None).map(drop)
        }
    });
    let mut reasons: HashMap<&Path, String> = HashMap::new();
    for ((_, path), result) in new.iter().zip(task::parallel(checks.collect(), threads())) {
        if let Err(error) = result {
            reasons.insert(path, error.to_string());
        }
    }
    let readable: Vec<&Path> = new.iter().map(|(_, path)| path.as_path()).filter(|path| !reasons.contains_key(path)).collect();
    for path in missing_targets(places, &readable) {
        if let Some(path) = readable.iter().find(|known| **known == path) {
            reasons.insert(path, t!("desktop.arknights.targetMissing"));
        }
    }
    let usable: Vec<PathBuf> =
        wanted.iter().map(|(_, path)| path).filter(|path| !reasons.contains_key(path.as_path())).cloned().collect();
    let plan = upkeep::activation_plan(library, &usable)?;
    for path in &plan.skipped {
        reasons.insert(path, t!("desktop.arknights.rivalInUse"));
    }
    done.left_out = wanted
        .iter()
        .filter_map(|(name, path)| Some(LeftOut { version: name.clone(), reason: reasons.get(path.as_path())?.clone() }))
        .collect();
    let used: HashSet<&PathBuf> = plan.r#use.iter().collect();
    let mut off: Vec<PathBuf> = release.into_iter().map(|(_, path)| path).chain(plan.release).collect();
    if set.only {
        off.extend(finder.known.iter().flatten().map(|(_, path)| path.clone()));
    }
    let mut seen = HashSet::new();
    off.retain(|path| !used.contains(path) && !is_disabled(&file_name(path)) && seen.insert(path.clone()));
    let on = plan.r#use.iter().filter(|path| is_disabled(&file_name(path)));
    Ok((off.into_iter().map(|path| (path, false)).chain(on.map(|path| (path.clone(), true))).collect(), done))
}

/// Switches several versions at once, in one step.
pub fn use_versions(request: UseVersions) -> Result<UseOutcome> {
    switch_versions(&request, &[])
}

/// Picks the version of one part, or gives the part back to the game. A pick only adds the
/// selected layer; a release names every version shown.
pub fn use_part(request: UsePart) -> Result<UseOutcome> {
    let UsePart { choice, others, expected, approval } = request;
    let release = if choice.is_some() { Vec::new() } else { others.clone() };
    switch_versions(&UseVersions { r#use: choice.into_iter().collect(), release, expected, approval }, &others)
}

/// What the folders of a request come to before any is renamed.
enum Choice {
    /// How many of the versions asked for are used, when some conflict.
    Made(Option<usize>),
    Asked { approval: String, conflicts: Vec<SwitchedVersion> },
}

/// `listed` are versions a page showed beside those it asks for.
fn switch_versions(request: &UseVersions, listed: &[ModName]) -> Result<UseOutcome> {
    let few = [request.r#use.len(), request.release.len(), listed.len()].into_iter().all(|count| count <= 5000);
    ensure!(few, t!("arknights.errors.invalidPath"));
    let handling = Handling { live: true, take_back: true, announce: true };
    let (staged, reload, choice) = switch(handling, |places| choose_versions(places, request, listed))?;
    Ok(match choice {
        Choice::Asked { approval, conflicts } => UseOutcome::Confirm { approval, conflicts },
        Choice::Made(used_count) => UseOutcome::Done {
            used_count,
            reload_error: reload.error,
            reload: reload.done,
            changed: staged.into_iter().map(|item| SwitchedVersion { name: item.name, enabled: item.enable }).collect(),
        },
    })
}

fn choose_versions(places: &Paths, request: &UseVersions, listed: &[ModName]) -> Result<(Vec<(PathBuf, bool)>, Choice)> {
    let UseVersions { r#use, release, expected, approval } = request;
    let library = &places.library;
    let finder = Finder::new(library, r#use.len() + release.len() + listed.len())?;
    let mut folders: HashMap<String, PathBuf> = HashMap::new();
    for name in r#use.iter().chain(release).chain(listed) {
        let shown = expected.as_ref().and_then(|expected| expected.get(&name.id()).copied());
        // Versions that are only listed are looked at when the page said how they were.
        if folders.contains_key(&name.id()) || (shown.is_none() && !r#use.contains(name) && !release.contains(name)) {
            continue;
        }
        let folder = finder.find(name)?;
        let enabled = !is_disabled(&file_name(&folder));
        ensure!(shown.is_none_or(|shown| shown == enabled), t!("arknights.errors.partChanged"));
        folders.insert(name.id(), folder);
    }
    let mut wanted = Vec::new();
    for name in r#use {
        hidden::assert_character_visible(&name.character_name, GAME)?;
        files::assert_loadable(&folders[&name.id()], None)?;
        wanted.push(folders[&name.id()].clone());
    }
    let missing = missing_targets(places, &wanted.iter().map(PathBuf::as_path).collect::<Vec<_>>());
    ensure!(missing.is_empty() || r#use.len() > 1, t!("desktop.arknights.targetMissing"));
    wanted.retain(|folder| !missing.contains(folder));
    let plan = upkeep::activation_plan(library, &wanted)?;
    let mut disabled: Vec<PathBuf> = Vec::new();
    for folder in release.iter().map(|name| &folders[&name.id()]).chain(&plan.release) {
        if !disabled.contains(folder) && !plan.r#use.contains(folder) {
            disabled.push(folder.clone());
        }
    }
    // No folder is renamed before the user has confirmed this exact set.
    if let Some((approval, folders)) = confirmation(&plan, &disabled, approval.as_deref())? {
        let found = folders.iter().filter_map(|folder| layout::identify(library, folder));
        let conflicts = found.map(|found| SwitchedVersion { name: found.name, enabled: found.enabled }).collect();
        return Ok((Vec::new(), Choice::Asked { approval, conflicts }));
    }
    let used = (!plan.skipped.is_empty() || wanted.len() != r#use.len()).then_some(plan.r#use.len());
    let switches = disabled.into_iter().map(|folder| (folder, false));
    Ok((switches.chain(plan.r#use.into_iter().map(|folder| (folder, true))).collect(), Choice::Made(used)))
}

/// What the user has to agree to: its approval and the folders. Nothing when there is no conflict
/// or the approval is for this set.
fn confirmation(plan: &Activation, disabled: &[PathBuf], approval: Option<&str>) -> Result<Option<(String, Vec<PathBuf>)>> {
    let sorted = |folders: HashSet<&PathBuf>| {
        let mut folders: Vec<PathBuf> = folders.into_iter().cloned().collect();
        folders.sort();
        folders
    };
    let conflicts = sorted(plan.release.iter().chain(&plan.skipped).collect());
    if conflicts.is_empty() && approval.is_none() {
        return Ok(None);
    }
    let known = |folders: &[PathBuf]| {
        let row = |folder: &PathBuf| Ok((folder.to_string_lossy().into_owned(), filing::identity(folder)?));
        folders.iter().map(row).collect::<Result<Vec<_>>>()
    };
    let set = (known(&plan.r#use)?, known(&sorted(disabled.iter().collect()))?, known(&conflicts)?);
    let stamp = store::digest(js::stringify(&set).as_bytes());
    match approval {
        None => Ok(Some((stamp, conflicts))),
        Some(approval) => {
            ensure!(approval == stamp, t!("arknights.errors.partChanged"));
            Ok(None)
        }
    }
}

/// Reads one Mod again and gives it to the running game, whether or not something changed.
pub fn reload_mod(version: &ModName) -> Result<ReloadResult> {
    ensure!(runtime::process()?.is_some(), t!("arknights.errors.reloadNotRunning"));
    let held = Busy::turn()?;
    let folder = resolve_mod(&version.character_name, &version.mod_name)?;
    let enable = !is_disabled(&file_name(&folder));
    if enable {
        files::assert_loadable(&folder, None)?;
    }
    let item = Staged { name: version.clone(), enable, current: folder.clone(), target: folder };
    let concern = Concern { again: true, ..enabled::follow(std::slice::from_ref(&item))? };
    // Nothing was renamed, so there is nothing to put back.
    let ticket = live::enter(Vec::new(), concern, true, &held);
    drop(held);
    answer(ticket)
}

/// Makes bundles again for the running game, with what was finished for them meanwhile.
pub fn reload_bundles(bundles: Vec<String>) -> Result<ReloadResult> {
    ensure!(runtime::process()?.is_some(), t!("arknights.errors.reloadNotRunning"));
    let held = Busy::turn()?;
    let concern = Concern { bundles: bundles.into_iter().collect(), again: true, ..Concern::default() };
    let ticket = live::enter(Vec::new(), concern, false, &held);
    drop(held);
    answer(ticket)
}

/// Gives the running game everything that is different in the library, also what was edited or
/// moved in Explorer.
pub fn reload_changed() -> Result<ReloadResult> {
    ensure!(runtime::process()?.is_some(), t!("arknights.errors.reloadNotRunning"));
    tend();
    let held = Busy::turn()?;
    read_plan()?;
    let ticket = live::enter(Vec::new(), Concern::default(), false, &held);
    drop(held);
    answer(ticket)
}

/// Chooses the languages the recordings of a version are heard in, or goes back to the usual rule.
/// A running game gets what that changes.
pub fn choose_voices(version: &ModName, folders: Option<&[String]>) -> Result<ReloadResult> {
    let folder = resolve_mod(&version.character_name, &version.mod_name)?;
    voices::choose(&folder, folders)?;
    notifications::notify_mods_changed(ModsChanged {
        mod_name: Some(version.mod_name.clone()),
        ..ModsChanged::of(GAME, &version.character_name)
    });
    if is_disabled(&file_name(&folder)) || runtime::process()?.is_none() {
        return Ok(ReloadResult::default());
    }
    reload_changed()
}

/// Tells pages that a version's label, notes or folder name changed.
pub(super) fn announce_label(character_name: &str, mod_name: &str) {
    notifications::notify_mods_changed(ModsChanged {
        mod_name: Some(mod_name.to_owned()),
        resources_unchanged: true,
        ..ModsChanged::of(GAME, character_name)
    });
}

/// Renames a version with its folder, so that the library reads the same in Explorer. What a
/// folder cannot be called is only shown.
pub fn rename_version(version: &ModName, name: &str) -> Result<Renamed> {
    let ModName { character_name, mod_name } = version;
    live::wait_for_patch();
    let held = Busy::turn()?;
    let library = paths().library;
    let current = resolve_mod(character_name, mod_name)?;
    let folder = file_name(&current);
    let before = strip_disabled(&folder);
    let label = super::super::placement::safe_name(name, "未命名");
    let mut renamed = Renamed { display_name: name.to_owned(), mod_name: mod_name.clone(), path: current.clone() };
    if label != before {
        let parent = current.parent().unwrap_or(&current);
        let free = filing::available_name(parent, &label, &mut HashSet::new(), before)?;
        let prefix = if is_disabled(&folder) { layout::PREFIX } else { "" };
        renamed.path = parent.join(format!("{prefix}{free}"));
        store::transaction(|| {
            filing::move_rows(&store::owner(&current), &store::owner(&renamed.path))?;
            files::rename_directory(&current, &renamed.path)
        })?;
        let found = layout::identify(&library, &renamed.path).with_context(|| t!("arknights.errors.invalidPath"))?;
        renamed.mod_name = found.name.mod_name;
        let to = ModName::new(character_name, &renamed.mod_name);
        settings_migration::follow(&[Moved { from: version.clone(), to }])?;
        state::with(|state| state.known = None);
    }
    let folder = file_name(&renamed.path);
    let shown = if name == strip_disabled(&folder) { "" } else { name };
    metadata::update_metadata(&renamed.path, json!({ "displayName": shown }))?;
    drop(held);
    announce_label(character_name, &renamed.mod_name);
    Ok(renamed)
}
