//! Hands switches to the running game. Folders are renamed one request after the other; while a
//! patch is made for the first, the next ones collect and go together.

use std::{
    collections::HashMap,
    sync::{Condvar, Mutex, MutexGuard, PoisonError},
};

use super::{
    super::{
        problems,
        reload::{self, Concern, Handed, LeftOut},
        worker::INPUT_CHANGED,
    },
    enabled::{current_plan, read_plan},
    state::{self, Busy},
    switching::{self, Staged},
};
use crate::prelude::*;

/// A request whose folders are renamed.
struct Waiting {
    ticket: u64,
    staged: Vec<Staged>,
    concern: Concern,
    /// The folders go back when the game does not take it.
    take_back: bool,
}

#[derive(Default)]
struct Queue {
    running: bool,
    tickets: u64,
    waiting: Vec<Waiting>,
    /// The answer of each request until it is taken.
    answers: HashMap<u64, std::result::Result<Handed, String>>,
}

static QUEUE: Mutex<Option<Queue>> = Mutex::new(None);
static MOVED: Condvar = Condvar::new();

fn lock() -> MutexGuard<'static, Option<Queue>> {
    QUEUE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn with<R>(action: impl FnOnce(&mut Queue) -> R) -> R {
    action(lock().get_or_insert_default())
}

/// Takes a place in the queue. Only while the folders are held, so that the order of the queue is
/// the order in which they were renamed.
pub(super) fn enter(staged: Vec<Staged>, concern: Concern, take_back: bool, _held: &Busy) -> u64 {
    with(|queue| {
        queue.tickets += 1;
        queue.waiting.push(Waiting { ticket: queue.tickets, staged, concern, take_back });
        queue.tickets
    })
}

/// Waits until no patch reads the library's folders.
pub(super) fn wait_for_patch() {
    drop(
        MOVED.wait_while(lock(), |queue| queue.get_or_insert_default().running).unwrap_or_else(PoisonError::into_inner),
    );
}

/// How many requests wait for the next patch.
#[cfg(test)]
pub(super) fn waiting() -> usize {
    with(|queue| queue.waiting.len())
}

pub(super) fn is_running() -> bool {
    with(|queue| queue.running)
}

/// Waits until the game was given a request, together with whatever came since. After an error the
/// folders are back where they were, when the request asked for that.
pub(super) fn wait(ticket: u64) -> std::result::Result<Handed, Error> {
    loop {
        let batch = {
            let mut queue = MOVED
                .wait_while(lock(), |queue| {
                    let queue = queue.get_or_insert_default();
                    queue.running && !queue.answers.contains_key(&ticket)
                })
                .unwrap_or_else(PoisonError::into_inner);
            let queue = queue.get_or_insert_default();
            if let Some(answer) = queue.answers.remove(&ticket) {
                return answer.map_err(Error::msg);
            }
            // Whoever worked on it broke off.
            ensure!(!queue.waiting.is_empty(), t!("arknights.errors.workerFailed"));
            queue.running = true;
            std::mem::take(&mut queue.waiting)
        };
        let running = Running;
        hand_over(batch);
        drop(running);
    }
}

/// The queue goes on whatever happened to the one that worked.
struct Running;

impl Drop for Running {
    fn drop(&mut self) {
        with(|queue| queue.running = false);
        MOVED.notify_all();
    }
}

fn merged(batch: &[Waiting]) -> Concern {
    let mut all = Concern::default();
    for Waiting { concern, take_back, .. } in batch {
        // The last switch of a version counts.
        all.mods.retain(|id| !concern.switched_off.contains(id));
        all.needed.retain(|id| !concern.switched_off.contains(id));
        all.mods.extend(concern.mods.iter().cloned());
        if *take_back {
            all.needed.extend(concern.mods.iter().cloned());
        }
        all.bundles.extend(concern.bundles.iter().cloned());
        all.again |= concern.again;
    }
    all
}

fn hand_over(batch: Vec<Waiting>) {
    let concern = merged(&batch);
    let send = || current_plan().and_then(|plan| Ok((reload::hand_over(&plan, &concern)?, plan)));
    let result = send().or_else(|error| {
        // A file was edited or a folder renamed under the tools. What is there now is taken.
        if error_code(&error) != Some(INPUT_CHANGED) || with(|queue| !queue.waiting.is_empty()) {
            return Err(error);
        }
        read_plan()?;
        send()
    });
    match result {
        Ok((handed, plan)) => {
            if !handed.skipped.is_empty() {
                problems::record(&plan, &handed.skipped, &Value::Null, false);
            }
            with(|queue| {
                for item in &batch {
                    queue.answers.insert(item.ticket, Ok(handed.clone()));
                }
            });
        }
        Err(error) => give_back(batch, error),
    }
}

/// Puts folders back after a failure, unless later requests already build on them: then all of them
/// are tried together.
fn give_back(batch: Vec<Waiting>, error: Error) {
    // Nobody renames a folder or enters the queue meanwhile.
    let held = Busy::turn();
    let refused = error.downcast_ref::<LeftOut>().map(|out| out.ids.clone());
    let fails = |item: &Waiting| match &refused {
        // Only the requests that asked for a Mod the tools cannot use. The others go on.
        Some(ids) => item.concern.mods.iter().any(|id| ids.contains(id)),
        None => with(|queue| queue.waiting.is_empty()),
    };
    let (failed, rest): (Vec<_>, Vec<_>) = batch.into_iter().partition(fails);
    for item in failed.iter().rev().filter(|item| item.take_back) {
        switching::undo(&item.staged);
    }
    if !failed.is_empty() {
        state::with(|state| state.known = None);
    }
    with(|queue| {
        for item in failed {
            queue.answers.insert(item.ticket, Err(format!("{error:#}")));
        }
        let later = std::mem::take(&mut queue.waiting);
        queue.waiting = rest.into_iter().chain(later).collect();
    });
    drop(held);
}
