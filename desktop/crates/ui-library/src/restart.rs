//! Starting a game again whose Mods are read only at its start: closing it as the player would, taking its Mods out, and
//! starting it with those that are on now.

use qaqr_core::{
    api::games::{self, LaunchResult},
    task,
};
use qaqr_ui::prelude::*;

/// What is said about a restart replaces what was said before.
const MESSAGE: &str = "restart";

#[derive(Default)]
struct Restarting(bool);

impl Global for Restarting {}

/// A message about Mods that come with the next start, with the button for it.
pub fn offer(text: impl Into<SharedString>) -> Toast {
    Toast::new(text).info().key(MESSAGE).action(t!("desktop.restart.button"), ask).duration(std::time::Duration::from_secs(10))
}

/// Something that would be cut off. Not asked about while it runs.
fn blocked(game: &str, cx: &mut App) -> Option<String> {
    let imports = crate::imports::background(cx).is_some();
    games::restart_blocked(game).or_else(|| imports.then(|| t!("desktop.restart.busy")))
}

/// Closes the current game and starts it again once the user agreed.
pub fn ask(window: &mut Window, cx: &mut App) {
    let session = cx.session();
    let Some((game, name)) = session.read(cx).game().map(|game| (game.id.clone(), game.name.clone())) else { return };
    if cx.default_global::<Restarting>().0 {
        return;
    }
    if let Some(reason) = blocked(&game, cx) {
        return offer(reason).warning().show_in(window, cx);
    }
    Question::new(t!("desktop.restart.title", name = name))
        .detail(t!("desktop.restart.detail"))
        .action(t!("desktop.restart.button"))
        .then(window, cx, move |window, cx| start(game, window, cx));
}

fn start(game: String, window: &mut Window, cx: &mut App) {
    // The made-up profiles name the games of this PC.
    if std::env::var_os("GPUI_KIT_DRIVER").is_some() {
        return Toast::new("a script drives the program: no game is closed").warning().key(MESSAGE).show_in(window, cx);
    }
    // Something may have begun while the question was open.
    if let Some(reason) = blocked(&game, cx) {
        return offer(reason).warning().show_in(window, cx);
    }
    cx.default_global::<Restarting>().0 = true;
    Toast::new(t!("desktop.restart.working")).key(MESSAGE).progress(None).show_in(window, cx);
    cx.spawn(async move |cx| {
        let result = task::attempt(move || games::restart_game(&game)).await;
        cx.update(|cx| {
            cx.default_global::<Restarting>().0 = false;
            match result {
                Ok(LaunchResult { notice }) => {
                    let toast = Toast::new(t!("desktop.restart.started")).success().key(MESSAGE);
                    match notice.filter(|notice| !notice.is_empty()) {
                        Some(notice) => toast.detail(notice).sticky(),
                        None => toast,
                    }
                }
                Err(error) => Toast::error(&error).key(MESSAGE).sticky(),
            }
            .show(cx);
        });
    })
    .detach();
}
