//! What the manager has to say about a start of the game: what was built for it, whether its Mods
//! are active, and what was loaded last when it ended by accident.

use std::rc::Rc;

use qaqr_core::{
    api::arknights::{Crash, GAME_CRASHED, LAUNCHED, Launched, RUNTIME_TROUBLE, SwitchSet, arknights_switch_set},
    task,
};
use qaqr_ui::prelude::*;

/// Starts the game again, for the offer after an accident.
type Restart = Rc<dyn Fn(&mut Window, &mut App)>;

/// Call it once for the main window.
pub fn host_notices(window: &mut Window, cx: &mut App, restart: impl Fn(&mut Window, &mut App) + 'static) {
    let restart: Restart = Rc::new(restart);
    window
        .spawn(cx, async move |cx| {
            let mut launched = LAUNCHED.stream();
            while let Some(launched) = launched.next().await {
                if cx.update(|window, cx| say_built(&launched, window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    window
        .spawn(cx, async move |cx| {
            let mut trouble = RUNTIME_TROUBLE.stream();
            while let Some(text) = trouble.next().await {
                let shown = cx.update(|window, cx| {
                    Toast::new(text).warning().key("arknights-runtime").sticky().show_in(window, cx);
                });
                if shown.is_err() {
                    break;
                }
            }
        })
        .detach();
    window
        .spawn(cx, async move |cx| {
            let mut crashes = GAME_CRASHED.stream();
            while let Some(crash) = crashes.latest().await {
                let restart = restart.clone();
                if cx.update(|window, cx| ask_after_crash(crash, restart, window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
}

fn say_built(launched: &Launched, window: &Window, cx: &mut App) {
    if launched.built > 0 {
        let time = match launched.seconds {
            seconds @ 0..90 => t!("desktop.arknights.hd.seconds", count = seconds),
            seconds => t!("desktop.arknights.hd.minutes", count = seconds.div_ceil(60)),
        };
        let text = t!("desktop.arknights.built", count = launched.built, time = time);
        Toast::new(text).success().key("arknights-built").show_in(window, cx);
    }
}

/// A hint, worded as one: what was loaded last need not be the cause.
fn ask_after_crash(crash: Crash, restart: Restart, window: &mut Window, cx: &mut App) {
    let lines = crash
        .mods
        .iter()
        .map(|version| format!("{} · {}", version.character_name, version.mod_name.replace('›', " · ")));
    let (count, code) = (crash.mods.len(), format!("{:08X}", crash.code));
    Question::new(t!("desktop.arknights.crash.title"))
        .detail(t!("desktop.arknights.crash.detail", count = count, code = code))
        .lines(lines)
        .warning()
        .action(t!("desktop.arknights.crash.action"))
        .cancel_label(t!("desktop.arknights.crash.keep"))
        .then(window, cx, move |window, cx| {
            let release = crash.mods.clone();
            window
                .spawn(cx, async move |cx| {
                    let set = SwitchSet { release, ..SwitchSet::default() };
                    let done = task::attempt(move || arknights_switch_set(set)).await;
                    let _ = cx.update(|window, cx| match done {
                        Ok(_) => restart(window, cx),
                        Err(error) => Toast::error(&error).show_in(window, cx),
                    });
                })
                .detach();
        });
}
