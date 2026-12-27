//! Open unread store items and notices from the in-game window. One run owns
//! the mouse until the game loses focus, the overlay returns, or the list ends.
mod browse;
#[cfg(test)]
mod samples;
mod vision;
mod win;

use super::{CLIENT, GAME_ID, game_root};
use crate::{games::settings, overlay::window, prelude::*};
use std::{thread, time::Duration};

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadReport {
    pub opened: usize,
    pub left: usize,
}

pub fn read(cancel: CancelToken) -> Result<ReadReport> {
    let message = || t!("desktop.overlay.readDots.game");
    ensure!(settings::active_game_id() == GAME_ID, message());
    let config = settings::settings_game(Some(GAME_ID))?;
    let root = game_root(Path::new(&config.text("gamePath"))).context(message())?;
    let client = root.join(r"Client\Binaries\Win64").join(CLIENT);

    // Hide is an asynchronous window request. Never send input until the
    // overlay and its side panel have actually handed focus back.
    for _ in 0..50 {
        cancel.check()?;
        if !window::is_visible() {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    thread::sleep(Duration::from_millis(220));
    cancel.check()?;
    ensure!(!window::is_visible(), message());
    let game = win::Game::foreground(cancel, &client)?;
    let mut run = browse::Run::default();
    run.start(&game)?;
    Ok(ReadReport {
        opened: run.opened,
        left: run.left,
    })
}
