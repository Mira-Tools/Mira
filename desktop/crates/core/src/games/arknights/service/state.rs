//! Who works on the library or the loader, and what is known about the enabled Mods.

use std::{
    collections::HashSet,
    sync::{Condvar, Mutex, MutexGuard, PoisonError},
    thread::{self, ThreadId},
    time::Instant,
};

use super::enabled::Known;
use crate::prelude::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Holder {
    #[default]
    Nobody,
    /// A launch, a conversion, or another thing that takes its time. Whatever cannot wait for it
    /// is refused.
    Operation,
    /// Folders are renamed for a switch, or the manager follows changes made in Explorer. It is
    /// short: everyone waits for it.
    Moment,
}

#[derive(Default)]
pub(super) struct State {
    holder: Holder,
    /// The thread of a [`Holder::Moment`], which must not wait for itself.
    own: Option<ThreadId>,
    /// Ends the build that takes in enlarged pictures. Nobody asked for it, so a switch goes first.
    pub refresh: Option<CancelToken>,
    /// What was read of the enabled Mods. Nothing after files were changed outside.
    pub known: Option<Known>,
    /// Libraries that have a folder for every operator.
    pub initialized: HashSet<PathBuf>,
    /// An older library is being brought over. Everything else is refused.
    pub bringing: bool,
    pub bring_error: String,
    pub bring_failed: Option<Instant>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static CHANGED: Condvar = Condvar::new();

pub(super) fn with<R>(action: impl FnOnce(&mut State) -> R) -> R {
    action(lock().get_or_insert_default())
}

fn lock() -> MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Waits until `ready` says so, and runs `action` before anyone else gets to the state.
fn when<R>(ready: impl Fn(&State) -> bool, action: impl FnOnce(&mut State) -> R) -> R {
    let mut state = CHANGED
        .wait_while(lock(), |state| !ready(state.get_or_insert_default()))
        .unwrap_or_else(PoisonError::into_inner);
    action(state.get_or_insert_default())
}

pub(super) fn is_busy() -> bool {
    with(|state| state.bringing || state.holder == Holder::Operation)
}

/// Permission to work on the library, until it is dropped.
pub(super) struct Busy(());

impl Busy {
    fn take(holder: Holder, ready: impl Fn(&State) -> bool) -> Option<Self> {
        let own = thread::current().id();
        when(
            |state| ready(state) || state.own == Some(own),
            |state| {
                let free = state.holder == Holder::Nobody && !state.bringing;
                if free {
                    state.holder = holder;
                    state.own = (holder == Holder::Moment).then_some(own);
                }
                // Not `then_some`: one that is made is also dropped, which takes the lock again.
                free.then(|| Self(()))
            },
        )
    }

    /// Fails at once while another operation is going on.
    pub fn operation() -> Result<Self> {
        Self::take(Holder::Operation, |state| state.holder != Holder::Moment)
            .with_context(|| t!("arknights.errors.busy"))
    }

    /// Like [`Self::operation`], but waits for the build that takes in enlarged pictures. It is
    /// nearly done, and stopping it would cost the start more.
    pub fn launch() -> Result<Self> {
        let refreshing = with(|state| state.refresh.is_some());
        Self::take(Holder::Operation, |state| {
            state.holder == Holder::Nobody || (state.holder == Holder::Operation && !refreshing)
        })
        .with_context(|| t!("arknights.errors.busy"))
    }

    /// Waits for its turn, also for the end of a launch.
    pub fn turn() -> Result<Self> {
        if let Some(refresh) = with(|state| state.refresh.take()) {
            refresh.cancel();
        }
        Self::take(Holder::Moment, |state| state.holder == Holder::Nobody && !state.bringing)
            .with_context(|| t!("arknights.errors.busy"))
    }

    /// Nothing while an operation is going on.
    pub fn upkeep() -> Option<Self> {
        Self::take(Holder::Moment, |state| state.holder != Holder::Moment)
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        with(|state| {
            state.holder = Holder::Nobody;
            state.own = None;
        });
        CHANGED.notify_all();
    }
}

/// Marks that an older library is being brought over. False when that is going on already.
pub(super) fn start_bringing() -> bool {
    with(|state| {
        let first = !state.bringing;
        if first {
            state.bringing = true;
            state.bring_error.clear();
        }
        first
    })
}

pub(super) fn wait_for_operations() {
    when(|state| state.holder == Holder::Nobody, |_| ());
}

pub(super) fn stop_bringing(error: Option<&Error>) {
    with(|state| {
        state.bringing = false;
        state.known = None;
        if let Some(error) = error {
            state.bring_error = error.to_string();
            state.bring_failed = Some(Instant::now());
        }
    });
    CHANGED.notify_all();
}

pub(super) fn wait_for_library() {
    when(|state| !state.bringing, |_| ());
}
