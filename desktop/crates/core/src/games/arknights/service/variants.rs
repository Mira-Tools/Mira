//! Going through the versions of a part, and making their patches ahead.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, PoisonError},
};

use super::{
    super::{
        component,
        files::{file_name, is_disabled},
        filing,
        layout::{self, ModName, Version},
        plan::{self, ModEntry, Plan},
        reload::{self, Concern},
        runtime, upkeep,
    },
    NextOutcome, NextVersion, SwitchSet, current_plan,
    library::paths,
    live, state, switch_set,
    switching::check_usable,
};
use crate::{mods::store, prelude::*, support::collate};
use rand::seq::SliceRandom as _;

/// More versions than this are not made ahead.
const AHEAD: usize = 12;

/// The versions of a part in the order of their names. One that holds other parts as well is not
/// among them: switching it would change those too.
fn versions_of(library: &Path, part: &str) -> Result<Vec<Version>> {
    let parts = filing::all_values(filing::PART)?;
    let mut found = layout::all_versions(library)?;
    found.retain(|version| parts.get(&store::owner(&version.path)).is_some_and(|key| key == part));
    found.sort_by(|left, right| collate::compare_numeric(&left.mod_name, &right.mod_name));
    Ok(found)
}

fn name_of(library: &Path, version: &Version) -> Result<ModName> {
    Ok(layout::identify(library, &version.path).with_context(|| t!("arknights.errors.invalidPath"))?.name)
}

/// Where a choice among the versions of a part goes next: the places after `now`, the game's own
/// standing after the last version, or the others in any order, those that were not `shown` first.
fn order(count: usize, now: Option<usize>, random: Option<&dyn Fn(usize) -> bool>) -> Vec<usize> {
    let Some(shown) = random.filter(|_| count > 2) else {
        // With nothing in use the first version comes first.
        let start = now.unwrap_or(count - 1);
        return (1..=count).map(|step| (start + step) % count).filter(|at| Some(*at) != now).collect();
    };
    let mut others: Vec<_> = (0..count).filter(|at| Some(*at) != now).collect();
    others.shuffle(&mut rand::rng());
    others.sort_by_key(|at| shown(*at));
    others
}

/// Takes the next version of a part into use and passes over those that cannot be used. The last
/// ones shown are remembered, so that a random choice goes through all of them before one comes again.
pub fn next_version(request: &NextVersion) -> Result<NextOutcome> {
    static SHOWN: Mutex<Option<HashMap<String, HashSet<String>>>> = Mutex::new(None);
    let places = paths();
    let library = &places.library;
    let versions = versions_of(library, &request.part)?;
    ensure!(!versions.is_empty(), t!("desktop.arknights.noVersions"));
    let count = versions.len() + usize::from(request.original);
    let now = versions.iter().position(|version| version.enabled);
    let now = now.or(request.original.then_some(versions.len()));
    let label = |at: usize| versions.get(at).map_or_else(String::new, |version| version.mod_name.clone());
    let name = |at: usize| versions.get(at).map(|version| name_of(library, version)).transpose();
    let order = {
        let mut shown = SHOWN.lock().unwrap_or_else(PoisonError::into_inner);
        let shown = shown.get_or_insert_default().entry(request.part.clone()).or_default();
        if (0..count).all(|at| Some(at) == now || shown.contains(&label(at))) {
            shown.clear();
        }
        shown.extend(now.map(label));
        let is_shown = |at: usize| shown.contains(&label(at));
        order(count, now, request.random.then_some(&is_shown))
    };
    if order.is_empty() {
        let version = now.map(name).transpose()?.flatten();
        return Ok(NextOutcome { version, ..NextOutcome::default() });
    }
    let used = versions.iter().filter(|version| version.enabled).map(|version| name_of(library, version));
    let used: Vec<_> = used.collect::<Result<_>>()?;
    for next in order {
        if versions.get(next).is_some_and(|version| check_usable(&places, &version.path).is_err()) {
            continue;
        }
        let version = name(next)?;
        // The versions of a part exclude each other; whoever goes through them agreed to that.
        let release = used.iter().filter(|name| Some(*name) != version.as_ref()).cloned().collect();
        let done = switch_set(SwitchSet { r#use: version.iter().cloned().collect(), release, ..SwitchSet::default() })?;
        if let Some(left) = done.left_out.first() {
            bail!(left.reason.clone());
        }
        let mut shown = SHOWN.lock().unwrap_or_else(PoisonError::into_inner);
        shown.get_or_insert_default().entry(request.part.clone()).or_default().insert(label(next));
        drop(shown);
        prepare_versions(&request.part);
        return Ok(NextOutcome { version, reload: done.reload, reload_error: done.reload_error });
    }
    bail!(t!("desktop.ark.hotkeys.noVersions"))
}

/// Makes the patches for the other versions of a part while the game runs, one after the other.
/// Returns at once.
pub fn prepare_versions(part: &str) {
    static WAITING: Mutex<Option<String>> = Mutex::new(None);
    static BUSY: task::Solo = task::Solo::new();
    if !component::supports("bundle-variants-v1") || !matches!(runtime::process(), Ok(Some(_))) {
        return;
    }
    // Only the part that was opened last is worth the work.
    *WAITING.lock().unwrap_or_else(PoisonError::into_inner) = Some(part.to_owned());
    task::detach("arknights-prepare", || {
        let Some(_busy) = BUSY.begin() else { return };
        loop {
            let next = WAITING.lock().unwrap_or_else(PoisonError::into_inner).take();
            let Some(part) = next else { return };
            let superseded = || WAITING.lock().unwrap_or_else(PoisonError::into_inner).is_some();
            if let Err(error) = prepare(&part, &superseded) {
                debug!("Arknights versions: {error:#}");
            }
        }
    });
}

pub(super) fn prepare(part: &str, superseded: &dyn Fn() -> bool) -> Result<()> {
    let library = paths().library;
    let versions = versions_of(&library, part)?;
    let choices = versions.iter().filter(|version| !version.enabled).map(Some).chain([None]);
    for choice in choices.take(AHEAD + 1) {
        if superseded() || live::is_running() || state::is_busy() {
            return Ok(());
        }
        let current = current_plan()?;
        let Some(plan) = with_choice(&library, &current, &versions, choice)? else { continue };
        reload::prepare(&plan, &Concern::default())?;
    }
    Ok(())
}

/// What would be enabled if the part showed `choice`, nothing for the game's own.
fn with_choice(
    library: &Path,
    current: &Arc<Plan>,
    versions: &[Version],
    choice: Option<&Version>,
) -> Result<Option<Plan>> {
    let mut off: HashSet<PathBuf> = HashSet::new();
    match choice {
        Some(version) => off.extend(upkeep::rivals(library, &version.path)?),
        None => off.extend(versions.iter().filter(|version| version.enabled).map(|version| version.path.clone())),
    }
    let mut entries: Vec<ModEntry> =
        current.mods.iter().map(|supply| supply.entry.clone()).filter(|entry| !off.contains(&entry.path)).collect();
    if let Some(version) = choice {
        entries.push(ModEntry { path: version.path.clone(), name: name_of(library, version)?.id() });
    } else if off.is_empty() {
        return Ok(None);
    }
    let plan = plan::read(library, plan::in_order(entries), Some(current))?;
    let usable = choice.is_none_or(|version| !plan.refused.iter().any(|refused| refused.entry.path == version.path));
    // Its folder is named as it is while it is off, and has to be the one it will have.
    Ok(usable.then_some(plan).filter(|_| choice.is_none_or(|version| is_disabled(&file_name(&version.path)))))
}

#[cfg(test)]
mod tests {
    use super::order;

    #[test]
    fn versions_take_turns_in_order_or_at_random_without_repeating() {
        assert_eq!(order(3, Some(1), None), [2, 0]);
        assert_eq!(order(3, None, None), [0, 1, 2]);
        assert!(order(1, Some(0), None).is_empty());
        for _ in 0..8 {
            let random = order(5, Some(2), Some(&|at| at == 0 || at == 4));
            let (mut new, mut shown) = (random[..2].to_vec(), random[2..].to_vec());
            (new.sort_unstable(), shown.sort_unstable());
            assert_eq!((new, shown), (vec![1, 3], vec![0, 4]));
        }
    }
}
