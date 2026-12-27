//! Messages that come by themselves: a new version of the program, and what the services have to say.

use qaqr_core::{
    api::maintenance::{self, InstallPhase, SOFTWARE_UPDATE_CHANGED, UpdateState},
    task,
};
use qaqr_ui::prelude::*;

const VERSION: &str = "software-update";

pub fn follow(window: &Window, cx: &mut App) {
    let window = window.window_handle();
    cx.spawn(async move |cx| {
        let mut changes = SOFTWARE_UPDATE_CHANGED.stream();
        let mut announced = String::new();
        let first = task::attempt(|| {
            let state = maintenance::software_update_state();
            Ok((state, maintenance::after_upgrade()))
        })
        .await;
        let mut state = first.ok().map(|(state, notes)| {
            if let Some(notes) = notes {
                let _ = window.update(cx, |_, window, cx| qaqr_ui_settings::show_updates(notes, window, cx));
            }
            state
        });
        loop {
            if let Some(state) = &state {
                if state.installer.as_ref().is_some_and(|update| update.phase == InstallPhase::Restarting) {
                    cx.update(crate::window::quit);
                    break;
                }
                cx.update(|cx| announce(state, &mut announced, cx));
            }
            state = changes.latest().await;
            if state.is_none() {
                break;
            }
        }
    })
    .detach();
}

/// Says once that there is a new version. The user can put it off for good.
fn announce(state: &UpdateState, announced: &mut String, cx: &mut App) {
    let version = state.announced().map(|release| release.version.clone()).unwrap_or_default();
    if *announced == version {
        return;
    }
    announced.clone_from(&version);
    if version.is_empty() {
        return Toast::dismiss(VERSION, cx);
    }
    let dismissed = version.clone();
    Toast::new(t!("settings.updates.notice", version = version))
        .info()
        .key(VERSION)
        .sticky()
        .action(t!("settings.updates.viewUpdate"), |_, cx| {
            session::open(Route::Settings(Some("about".into())), cx);
        })
        .on_dismiss(move |_, _| {
            let version = dismissed.clone();
            task::detach("software update", move || {
                if let Err(error) = maintenance::software_update_dismiss(&version) {
                    log::warn!("the notice will come again: {error:#}");
                }
            });
        })
        .show(cx);
}
