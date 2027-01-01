//! Mods that the running game takes over without loading its scripts again, which would hold it up for seconds.
//!
//! The name of a folder stays the one record of whether a Mod is on. Where the engine can switch the folders it has
//! loaded (`pack` of `control.md`), it is told after the rename. What it has not loaded, or what was changed meanwhile,
//! still needs its scripts, and so does a Mod whose parts another one uses. The engine keeps what it was told through a
//! load of the scripts, so a Mod that was switched off here and comes back with such a load is switched on again after it.

use std::{
    collections::{BTreeMap, BTreeSet, hash_map::DefaultHasher},
    fs,
    hash::{Hash, Hasher},
    sync::{
        LazyLock, Mutex, MutexGuard, PoisonError,
        mpsc::{self, RecvTimeoutError, Sender},
    },
    time::{Duration, SystemTime},
};

use super::{Engine, control::SPEC, control_for, pipe::Answer};
use crate::{
    games::{
        definitions::DISABLED_PREFIX,
        endfield::{
            control_pipe::{self, Connection, Control, ControlStatus, ReloadReply},
            efmr_live::{Pack, Packs},
        },
    },
    prelude::*,
    support::task,
};

pub(super) const FEATURE: &str = "pack";
/// The scripts can be loaded between the list and the command.
const TRIES: usize = 3;
/// A request has room for no more than about a thousand letters.
const MOST_WORDS: usize = 900;
/// How often it is seen whether the scripts were loaded anew.
const LOOK: Duration = Duration::from_secs(3);

/// A Mod whose folder got another name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Moved {
    /// The folder by the name it has while the Mod is on.
    pub folder: PathBuf,
    pub enabled: bool,
}

/// What of the library was switched while a game ran.
#[derive(Default)]
struct Known {
    /// The run this is about.
    process: Option<u32>,
    generation: Option<u32>,
    /// Folders by comparable path. One the game was told to leave out has what was in it then.
    folders: BTreeMap<String, Option<u64>>,
}

static KNOWN: Mutex<Known> = Mutex::new(Known { process: None, generation: None, folders: BTreeMap::new() });

/// Held for a whole switch, so that two of them do not interleave.
static SWITCHING: Mutex<()> = Mutex::new(());

fn known() -> MutexGuard<'static, Known> {
    KNOWN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Names, sizes and times of what is in a folder, by either of its names. What the manager notes beside a Mod is no part
/// of it.
fn contents(folder: &Path) -> Option<u64> {
    let parked = folder.with_file_name(format!("{DISABLED_PREFIX}{}", folder.file_name()?.to_string_lossy()));
    let root = [folder.to_path_buf(), parked].into_iter().find(|folder| folder.is_dir())?;
    let (mut files, mut next) = (BTreeSet::new(), vec![root.clone()]);
    while let Some(folder) = next.pop() {
        for entry in fs::read_dir(folder).ok()?.flatten() {
            let (path, data) = (entry.path(), entry.metadata().ok()?);
            if data.is_dir() {
                next.push(path);
            } else if !path.extension().is_some_and(|kind| kind.eq_ignore_ascii_case("json")) {
                let time = data.modified().ok().and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok()).unwrap_or_default();
                files.insert((path.strip_prefix(&root).map(Path::to_path_buf).ok()?, data.len(), time));
            }
        }
    }
    let mut hash = DefaultHasher::new();
    files.hash(&mut hash);
    Some(hash.finish())
}

/// What the engine has to do for a switch.
#[derive(Debug, Default, PartialEq, Eq)]
struct Plan {
    on: Vec<u32>,
    off: Vec<u32>,
}

/// Nothing when the scripts have to be loaded for it.
fn plan(root: &Path, packs: &[Pack], moved: &[Moved], is_as_left: impl Fn(&Path) -> bool) -> Option<Plan> {
    let paths: Vec<String> = packs.iter().map(|pack| paths::comparable(root.join(&pack.path))).collect();
    let is_below = |path: &str, folder: &str| path.strip_prefix(folder).is_some_and(|rest| rest.starts_with('\\'));
    let mut plan = Plan::default();
    for Moved { folder, enabled } in moved {
        let own = paths::comparable(folder);
        // A script beside the Mods of an item makes one of all of them.
        if paths.iter().any(|path| is_below(&own, path)) {
            return None;
        }
        let inside: Vec<&Pack> =
            packs.iter().zip(&paths).filter(|(_, path)| **path == own || is_below(path, &own)).map(|(pack, _)| pack).collect();
        let to_change = inside.iter().filter(|pack| pack.enabled != *enabled).map(|pack| pack.index);
        if *enabled {
            let comes_back = inside.iter().any(|pack| !pack.enabled);
            if inside.is_empty() || comes_back && !is_as_left(folder) {
                return None;
            }
            plan.on.extend(to_change);
        } else {
            plan.off.extend(to_change);
        }
    }
    Some(plan)
}

fn numbers(numbers: &[u32]) -> String {
    numbers.iter().map(u32::to_string).collect::<Vec<_>>().join(",")
}

impl Plan {
    fn is_empty(&self) -> bool {
        self.on.is_empty() && self.off.is_empty()
    }

    fn words(&self, generation: u32) -> Vec<String> {
        let (on, off) = (numbers(&self.on), numbers(&self.off));
        let (verb, first, rest) = match (self.on.is_empty(), self.off.is_empty()) {
            (true, _) => ("disable", off, None),
            (false, true) => ("enable", on, None),
            (false, false) => ("enable", on, Some(off)),
        };
        let words = [verb.to_owned(), generation.to_string(), first];
        words.into_iter().chain(rest.into_iter().flat_map(|off| ["disable".to_owned(), off])).collect()
    }
}

/// Lists the packs, has `choose` plan for them and carries that out in one go, so that no picture shows half of it.
/// False when nothing was done because the scripts are needed or the engine refused.
fn carry_out(connection: &mut Connection, mut choose: impl FnMut(&Packs) -> Option<Plan>) -> Answer<bool> {
    for _ in 0..TRIES {
        let packs: Packs = connection.request(FEATURE, &[])?.read(&SPEC)?;
        let Some(plan) = choose(&packs) else { return Ok(false) };
        known().generation = Some(packs.generation);
        if plan.is_empty() {
            return Ok(true);
        }
        let words = plan.words(packs.generation);
        if words.iter().map(String::len).sum::<usize>() > MOST_WORDS {
            return Ok(false);
        }
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        match connection.request(FEATURE, &words)?.read::<ReloadReply>(&SPEC) {
            Ok(reply) => {
                known().generation = reply.generation;
                // No names: this goes into the log.
                info!("[Engine] Mods switched in the game: {} on, {} off, {:.0} ms", plan.on.len(), plan.off.len(), reply.ms);
                return Ok(true);
            }
            Err(error) if error.remote() == Some("stale") => {}
            Err(error) if error.remote().is_some() => {
                info!("[Engine] Mods were not switched in the game: {error}");
                return Ok(false);
            }
            Err(error) => return Err(error),
        }
    }
    Ok(false)
}

/// Remembers what was switched in this run.
fn remember(process: u32, moved: &[Moved]) {
    let mut known = known();
    if known.process != Some(process) {
        *known = Known { process: Some(process), ..Default::default() };
    }
    for Moved { folder, enabled } in moved {
        let key = paths::comparable(folder);
        match enabled {
            true => drop(known.folders.entry(key).or_default()),
            false => drop(known.folders.insert(key, contents(folder))),
        }
    }
}

/// Has the running game take over Mods whose folders were renamed. True when it shows them that way now.
fn follow_in(root: &Path, control: &Control, moved: &[Moved]) -> bool {
    let _switching = SWITCHING.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(process) = control.process() else { return false };
    let control = control.clone().in_process(process);
    let is_as_left = |folder: &Path| {
        let left = known().folders.get(&paths::comparable(folder)).copied().flatten();
        left.is_some() && left == contents(folder)
    };
    let done = control.session(|connection| {
        let status: ControlStatus = connection.request("status", &[])?.read(&SPEC)?;
        let can = status.features.iter().flatten().any(|feature| feature == FEATURE);
        if !can || !status.ready || status.reloading {
            return Ok(None);
        }
        carry_out(connection, |packs| plan(root, &packs.packs, moved, is_as_left)).map(Some)
    });
    match done {
        Ok(None) => false,
        Ok(Some(done)) => {
            remember(process, moved);
            done
        }
        Err(error) => {
            debug!("[Engine] Mods stay as they are in the game: {error}");
            remember(process, moved);
            false
        }
    }
}

/// Switches on what was left out of this run and has been back in the library since the scripts were loaded.
fn settle_in(root: &Path, control: &Control) {
    let _switching = SWITCHING.lock().unwrap_or_else(PoisonError::into_inner);
    let returned = |packs: &Packs| {
        let known = known();
        let is_back = |pack: &&Pack| {
            let folder = root.join(&pack.path);
            let path = paths::comparable(&folder);
            let is_ours = known.folders.keys().any(|own| path == *own || path.starts_with(&format!("{own}\\")));
            !pack.enabled && is_ours && folder.exists()
        };
        Some(Plan { on: packs.packs.iter().filter(is_back).map(|pack| pack.index).collect(), off: Vec::new() })
    };
    if let Err(error) = control.session(|connection| carry_out(connection, returned)) {
        debug!("[Engine] the Mods of the game were not compared: {error}");
    }
}

/// After the game loaded its scripts at the manager's request.
pub fn settle(game_id: &str) {
    let (Some(engine), Some(control)) = (Engine::of(game_id), control_for(game_id)) else { return };
    let has_any = {
        let known = known();
        known.process.is_some() && known.process == control.process() && !known.folders.is_empty()
    };
    if has_any {
        settle_in(&engine.root, &control);
    }
}

enum Job {
    Follow(String, Vec<Moved>),
    Watch(String),
}

/// Carries switches out behind the pages, and looks for loads of the scripts as long as a game runs in which something
/// was switched.
static WORKER: LazyLock<Sender<Job>> = LazyLock::new(|| {
    let (sender, jobs) = mpsc::channel();
    task::detach("engine-packs", move || {
        let mut watched: Option<(Engine, Control, u32)> = None;
        loop {
            let job = match &watched {
                Some(_) => jobs.recv_timeout(LOOK),
                None => jobs.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            let game_id = match job {
                Ok(Job::Follow(game_id, moved)) => {
                    follow_now(&game_id, &moved);
                    game_id
                }
                Ok(Job::Watch(game_id)) => game_id,
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {
                    if let Some((engine, control, process)) = &watched {
                        if !control_pipe::is_running(*process) {
                            watched = None;
                            continue;
                        }
                        let now = control.status_if_free().ok().flatten().filter(|status| status.ready && !status.reloading);
                        let before = known().generation;
                        if now.is_some_and(|status| status.generation.is_some() && status.generation != before) {
                            settle_in(&engine.root, control);
                        }
                    }
                    continue;
                }
            };
            let process = known().process;
            let found = Engine::of(&game_id).zip(control_for(&game_id)).zip(process);
            watched = found.map(|((engine, control), process)| (engine, control.in_process(process), process));
        }
    });
    sender
});

fn follow_now(game_id: &str, moved: &[Moved]) -> bool {
    let (Some(engine), Some(control)) = (Engine::of(game_id), control_for(game_id)) else { return false };
    follow_in(&engine.root, &control, moved)
}

/// Has the running game show Mods as their folders are named now. True when it does, without a load of its scripts.
pub fn follow(game_id: &str, moved: &[Moved]) -> bool {
    let done = !moved.is_empty() && follow_now(game_id, moved);
    if known().process.is_some() {
        let _ = WORKER.send(Job::Watch(game_id.to_owned()));
    }
    done
}

/// The same for somebody who does not wait for the game, which answers only while it draws.
pub fn follow_later(game_id: &str, moved: Vec<Moved>) {
    if !moved.is_empty() && control_for(game_id).is_some_and(|control| control.is_running()) {
        let _ = WORKER.send(Job::Follow(game_id.to_owned(), moved));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::games::{
        endfield::control_pipe::tests::{Answer as Reply, FakePipe},
        test_files::write,
    };

    /// An engine with these Mod folders and whether they are on, which only the last reply changes.
    fn serve(folders: &[(&str, bool)]) -> (FakePipe, Arc<Mutex<Vec<(String, bool)>>>) {
        let packs: Vec<(String, bool)> = folders.iter().map(|(path, on)| (path.replace('/', "\\"), *on)).collect();
        let packs = Arc::new(Mutex::new(packs));
        let (held, mut generation) = (packs.clone(), 4);
        let pipe = FakePipe::serve(move |request| {
            let words: Vec<&str> = request.arguments.iter().map(String::as_str).collect();
            let mut packs = held.lock().unwrap();
            Reply::Json(match (request.command.as_str(), &words[..]) {
                ("status", _) => json!({ "ok": true, "ready": true, "generation": generation, "features": ["pack"] }),
                ("pack", []) => {
                    let rows = packs.iter().enumerate().map(|(index, (path, on))| json!({ "index": index, "path": path, "enabled": on }));
                    json!({ "ok": true, "generation": generation, "packs": rows.collect::<Vec<_>>() })
                }
                ("pack", ["enable", "4", ..]) if packs.len() == 1 => {
                    generation = 5;
                    json!({ "ok": false, "error": "stale" })
                }
                ("pack", [_, _, "0"]) if packs[0].0.ends_with("Base") => json!({ "ok": false, "error": "required", "requiredBy": [] }),
                ("pack", [verb, _, rest @ ..]) => {
                    for (place, list) in rest.iter().step_by(2).enumerate() {
                        for index in list.split(',').map(|index| index.parse::<usize>().unwrap()) {
                            packs[index].1 = (*verb == "enable") == (place == 0);
                        }
                    }
                    generation += 1;
                    json!({ "ok": true, "generation": generation, "ms": 40.2 })
                }
                other => panic!("{other:?}"),
            })
        });
        (pipe, packs)
    }

    fn moved(root: &Path, folder: &str, enabled: bool) -> Moved {
        Moved { folder: root.join(folder), enabled }
    }

    #[test]
    fn only_what_is_loaded_and_unchanged_is_switched_without_the_scripts() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let pack = |index, path: &str, enabled| Pack { index, path: path.replace('/', "\\"), enabled, ..Default::default() };
        let packs = [
            pack(0, "Mods/角色/Role/Coat", true),
            pack(1, "Mods/角色/Role/Dress/a", false),
            pack(2, "Mods/角色/Role/Dress/b", false),
            pack(3, "mods/角色/Loose", true),
        ];
        let plan = |moves: &[(&str, bool)], is_as_left: bool| {
            let moves: Vec<Moved> = moves.iter().map(|(folder, enabled)| moved(root, folder, *enabled)).collect();
            super::plan(root, &packs, &moves, |_| is_as_left)
        };
        let swap = plan(&[("Mods/角色/role/coat", false), ("Mods/角色/Role/Dress", true)], true).unwrap();
        assert_eq!(swap, Plan { on: vec![1, 2], off: vec![0] });
        assert_eq!(swap.words(7), ["enable", "7", "1,2", "disable", "0"]);
        assert_eq!(Plan { on: vec![], off: vec![0] }.words(7), ["disable", "7", "0"]);
        // Another version of it was put there meanwhile.
        assert_eq!(plan(&[("Mods/角色/Role/Dress", true)], false), None);
        // The game has it that way already, or never had it.
        assert_eq!(plan(&[("Mods/角色/Role/Coat", true), ("Mods/角色/Role/New", false)], false), Some(Plan::default()));
        assert_eq!(plan(&[("Mods/角色/Role/New", true)], true), None);
        assert_eq!(plan(&[("Mods/角色/Role/Coats", false)], true), Some(Plan::default()));
        // A script beside it holds all Mods of the item.
        assert_eq!(plan(&[("Mods/角色/Loose/One", false)], true), None);
    }

    #[test]
    fn a_mod_goes_and_comes_back_while_the_game_runs() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let mods = root.join("Mods/Role");
        write(root, "Mods/Role/Coat/mod.ini", "[A]");
        let (pipe, packs) = serve(&[("Mods/Role/Coat", true), ("Mods/Role/Hat", true)]);
        let control = pipe.control(&SPEC);
        let rename = |from: &str, to: &str| fs::rename(mods.join(from), mods.join(to)).unwrap();
        let states = || packs.lock().unwrap().iter().map(|(_, on)| *on).collect::<Vec<_>>();
        rename("Coat", "DISABLED_Coat");
        assert!(follow_in(root, &control, &[moved(root, "Mods/Role/Coat", false)]));
        assert_eq!((pipe.requests(), states()), (vec!["status".into(), "pack".into(), "pack disable 4 0".into()], vec![false, true]));
        rename("DISABLED_Coat", "Coat");
        assert!(follow_in(root, &control, &[moved(root, "Mods/Role/Coat", true)]) && states() == [true, true]);
        // With other files it has to be loaded, and is switched on after that.
        rename("Coat", "DISABLED_Coat");
        follow_in(root, &control, &[moved(root, "Mods/Role/Coat", false)]);
        write(root, "Mods/Role/DISABLED_Coat/mod.ini", "[A]\nb=1");
        settle_in(root, &control);
        assert_eq!(states(), [false, true], "it is still off in the library");
        rename("DISABLED_Coat", "Coat");
        assert!(!follow_in(root, &control, &[moved(root, "Mods/Role/Coat", true)]) && states() == [false, true]);
        settle_in(root, &control);
        assert_eq!(states(), [true, true]);
        // What somebody else left out of this run is theirs.
        packs.lock().unwrap()[1].1 = false;
        write(root, "Mods/Role/Hat/mod.ini", "");
        settle_in(root, &control);
        assert_eq!(states(), [true, false]);
    }

    #[test]
    fn a_refusal_leaves_it_to_a_load_and_an_old_list_is_read_again() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let (pipe, _) = serve(&[("Mods/Role/Base", true), ("Mods/Role/Hat", true)]);
        assert!(!follow_in(root, &pipe.control(&SPEC), &[moved(root, "Mods/Role/Base", false)]));
        write(root, "Mods/Role/Coat/mod.ini", "");
        let (pipe, packs) = serve(&[("Mods/Role/Coat", false)]);
        let control = pipe.control(&SPEC);
        remember(control.process().unwrap(), &[moved(root, "Mods/Role/Coat", false)]);
        assert!(follow_in(root, &control, &[moved(root, "Mods/Role/Coat", true)]) && packs.lock().unwrap()[0].1);
        assert_eq!(pipe.requests(), ["status", "pack", "pack enable 4 0", "pack", "pack enable 5 0"]);
        // An engine without the command is asked nothing else.
        let old = FakePipe::serve(|_| Reply::Json(json!({ "ok": true, "ready": true, "features": ["settings"] })));
        assert!(!follow_in(root, &old.control(&SPEC), &[moved(root, "Mods/Role/Coat", false)]));
        assert_eq!(old.requests(), ["status"]);
    }
}
