//! Stays with the game after a start: whether its Mods are active, and what was loaded last when
//! it ends by accident.

use std::{
    collections::HashSet,
    fs,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use windows::Win32::{
    Foundation::{HANDLE, WAIT_OBJECT_0},
    System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    },
};

use super::{
    super::{GAME, component, enhance, layout::ModName, runtime},
    Launched, current_plan,
    library::paths,
};
use crate::{
    prelude::*,
    support::logger::{self, Area, Level},
};

/// The manager started the game.
pub static LAUNCHED: Topic<Launched> = Topic::new();
/// What is wrong with the Mods of the game that was just started, in words.
pub static RUNTIME_TROUBLE: Topic<String> = Topic::new();
/// The game ended by accident and Mods were loaded shortly before.
pub static GAME_CRASHED: Topic<Crash> = Topic::new();

/// The runtime is ready within seconds. Later is no sign of trouble on a slow machine.
const READY: Duration = Duration::from_secs(17);
/// Mods listed for a crash.
const LAST: usize = 6;

/// A hint, not a proof: these were loaded last.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Crash {
    /// The latest first.
    pub mods: Vec<ModName>,
    pub code: u32,
}

struct Process(OwnedHandle);

impl Process {
    fn open(pid: u32) -> Option<Self> {
        // SAFETY: the new handle is owned by the value and closed with it.
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, pid).ok()?;
            Some(Self(OwnedHandle::from_raw_handle(handle.0)))
        }
    }

    /// Its exit code when it ends within the time.
    fn ended_within(&self, time: Duration) -> Option<u32> {
        let handle = HANDLE(self.0.as_raw_handle());
        let mut code = 0;
        // SAFETY: the handle is open and `code` outlives the call.
        unsafe {
            if WaitForSingleObject(handle, time.as_millis() as u32) != WAIT_OBJECT_0 {
                return None;
            }
            GetExitCodeProcess(handle, &mut code).ok()?;
        }
        Some(code)
    }
}

/// The game the manager started last, and when.
static STARTED: Mutex<Option<(u32, Instant)>> = Mutex::new(None);

/// Whether the manager started this game a moment ago, so that its runtime may not answer yet.
pub(in super::super) fn is_starting(pid: u32) -> bool {
    let started = *STARTED.lock().unwrap_or_else(PoisonError::into_inner);
    started.is_some_and(|(own, time)| own == pid && time.elapsed() < READY)
}

/// Stays with a game the manager started, on a thread of its own.
pub(super) fn start(pid: u32) {
    *STARTED.lock().unwrap_or_else(PoisonError::into_inner) = Some((pid, Instant::now()));
    #[cfg(test)]
    if super::super::worker::fake::tools().is_some() {
        return;
    }
    task::detach("arknights-game", move || {
        let Some(process) = Process::open(pid) else { return };
        let mut ended = process.ended_within(READY);
        if ended.is_none()
            && component::supports("runtime-status-v2")
            && let Some(trouble) = trouble(pid)
        {
            logger::event(
                Area::Mod,
                Level::Warn,
                t!("desktop.arknights.runtime.log"),
                json!({ "game": GAME, "reason": trouble }),
            );
            RUNTIME_TROUBLE.emit(trouble);
        }
        while ended.is_none() {
            ended = process.ended_within(Duration::from_secs(3600));
        }
        enhance::resume();
        if let Some(crash) = ended.filter(|code| is_accident(*code)).and_then(last_loaded) {
            let mods: Vec<_> = crash.mods.iter().map(ModName::id).collect();
            let details = json!({ "game": GAME, "exitCode": format!("{:08X}", crash.code), "lastLoaded": mods });
            logger::event(Area::Mod, Level::Warn, t!("desktop.arknights.crash.log"), details);
            GAME_CRASHED.emit(crash);
        }
    });
}

/// An exception ends a process with its code. Whoever closes the game from outside uses 1.
fn is_accident(code: u32) -> bool {
    code >= 0x8000_0000 || code == 3
}

/// Why Mods are not, or not fully, active. Nothing when all is well.
fn trouble(pid: u32) -> Option<String> {
    match runtime::status(pid) {
        Ok(status) => describe(&status),
        Err(error) if error_code(&error) == Some(runtime::NO_RUNTIME) => {
            // It says why it gave up in its file.
            let written = runtime::written().filter(|status| status.pid == pid);
            Some(written.as_ref().and_then(describe).unwrap_or_else(|| t!("desktop.arknights.runtime.silent")))
        }
        Err(error) => Some(t!("desktop.arknights.runtime.inactive", detail = format!("{error:#}"))),
    }
}

fn describe(status: &runtime::Status) -> Option<String> {
    match status.state.as_deref() {
        Some("active") if status.protocol == 1 => Some(t!("desktop.arknights.runtime.noSwitching")),
        Some("active") | None => None,
        Some("ended") => None,
        Some(_) => Some(t!("desktop.arknights.runtime.inactive", detail = status.detail)),
    }
}

/// The Mods whose bundles were loaded last, by the runtime's log.
fn last_loaded(code: u32) -> Option<Crash> {
    let log = fs::read(paths().root.join("runtime.log")).ok()?;
    let bundles = loaded_bundles(&String::from_utf8_lossy(&log));
    let plan = current_plan().ok()?;
    let mut mods = Vec::new();
    let mut seen = HashSet::new();
    for bundle in bundles {
        for supply in plan.mods.iter().filter(|supply| supply.shares.contains_key(&bundle)) {
            if mods.len() < LAST
                && let Some((character, name)) = supply.entry.name.split_once('/')
                && seen.insert(&supply.id)
            {
                mods.push(ModName::new(character, name));
            }
        }
    }
    (!mods.is_empty()).then_some(Crash { mods, code })
}

/// `<time> loaded: <bundle>`, the latest first and each once.
fn loaded_bundles(log: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let bundles = log.lines().rev().filter_map(|line| line.split_once(" loaded: "));
    let bundles = bundles.map(|(_, bundle)| bundle.trim().to_lowercase()).filter(|bundle| seen.insert(bundle.clone()));
    bundles.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_names_what_was_loaded_last() {
        let log = "10:00:00.000 runtime 1.0\n10:00:01.000 loaded: skinpack/a.ab\n10:00:02.000 loaded: Avg/b.ab\n\
                   10:00:03.000 patch: 1 bundles, 1 to swap in the game\n10:00:04.000 loaded: skinpack/a.ab\n";
        assert_eq!(loaded_bundles(log), ["skinpack/a.ab", "avg/b.ab"]);
        assert!(is_accident(0xC000_0005) && !is_accident(0) && !is_accident(1));
    }

    #[test]
    fn only_a_runtime_that_is_not_active_is_trouble() {
        let status = |state: &str, protocol| runtime::Status {
            state: Some(state.into()),
            protocol,
            detail: "x".into(),
            ..Default::default()
        };
        assert_eq!(describe(&status("active", 2)), None);
        assert!(describe(&status("active", 1)).is_some());
        assert!(describe(&status("unsupported", 0)).is_some_and(|text| text.contains('x')));
        assert_eq!(describe(&runtime::Status::default()), None);
    }
}
