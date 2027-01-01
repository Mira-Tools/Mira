//! Measures the running game with its Mods and without them. The in-game window goes out of the way for it, since the
//! game draws at another rate behind another window.

use super::game_picture::with_game_in_front;
use crate::{
    games::endfield::{
        control_pipe::{Control, Failure},
        efmr_live::{self as live, Performance},
    },
    prelude::*,
};

/// Answers when the comparison has ended, also when something stopped it.
pub fn run(control: &Control) -> Result<Performance> {
    let process = control.process().ok_or_else(|| control.spec.error(Failure::NotRunning))?;
    with_game_in_front(process, || t!("desktop.efmr.perf.behind"), |_| live::compare(control, live::STEP))
}
