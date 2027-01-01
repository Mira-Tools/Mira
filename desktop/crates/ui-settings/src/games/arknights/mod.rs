//! What only Arknights has: its loader's files, how pictures are enlarged, and options of a start.

pub mod hotkeys;
pub mod input;
pub mod loader;
pub mod quality;
mod watch;

use qaqr_core::{
    api::arknights::{self as api, LaunchOption, LaunchOptionStatus},
    task,
};
use qaqr_ui::prelude::*;

use crate::status::{Acting, Acts, Status, act, say};

/// Its texts, below `arknights.`.
fn key(option: LaunchOption) -> &'static str {
    match option {
        LaunchOption::OriginalHd => "originalHD",
        LaunchOption::Window => "window",
        LaunchOption::Mouse => "mouse",
        LaunchOption::Cursor => "cursor",
        LaunchOption::ScreenRefresh => "screenRefresh",
    }
}

fn option_text(option: LaunchOption, name: &str) -> String {
    t!(format!("arknights.{}.{name}", key(option)))
}

/// A switch that is applied at the next start and cannot change while the game runs.
pub struct OptionRow {
    option: LaunchOption,
    /// Something above it turned it off as well.
    locked: bool,
    status: Entity<Status<LaunchOptionStatus>>,
    acting: Acting,
}

impl Acts for OptionRow {
    fn acting(&mut self) -> &mut Acting {
        &mut self.acting
    }
}

impl OptionRow {
    pub fn new(option: LaunchOption, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let status = Status::new(&[], move || api::arknights_launch_option(option), window, cx);
        Self { option, locked: false, status, acting: Acting::default() }
    }

    pub fn show(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.acting.clear();
        self.status.update(cx, |status, cx| status.show(shown, cx));
    }

    pub fn lock(&mut self, locked: bool, cx: &mut Context<Self>) {
        if self.locked != locked {
            self.locked = locked;
            cx.notify();
        }
    }

    fn switch(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let option = self.option;
        let Some(game_path) = self.status.read(cx).value().map(|state| state.game_path.clone()) else { return };
        let done = move |row: &mut Self, state, cx: &mut Context<Self>| {
            row.status.update(cx, |status, cx| status.publish(state, cx));
            say(option_text(option, if enabled { "enabled" } else { "disabled" }), cx);
        };
        let work = move || api::arknights_set_launch_option(option, enabled, &game_path);
        act(self, "switch", task::attempt(work), done, cx);
    }
}

impl Render for OptionRow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let option = self.option;
        let status = self.status.read(cx);
        let state = status.value();
        let error = self.acting.error().or_else(|| status.error()).cloned();
        let note = match (error, state) {
            (Some(error), _) => Some((Tone::Danger, error)),
            (None, Some(state)) if state.game_running => Some((Tone::Warning, option_text(option, "gameRunning").into())),
            (None, Some(state)) if !state.supported => Some((Tone::Warning, option_text(option, "unsupported").into())),
            _ => None,
        };
        let enabled = state.is_some_and(|state| state.enabled);
        let changeable = state.is_some_and(|state| !state.game_running && (state.supported || state.enabled));
        let mut row = SettingRow::new(key(option), option_text(option, "label"))
            .description(option_text(option, "hint"))
            .disabled(self.locked)
            .control(
                Switch::new(key(option), enabled)
                    .disabled(self.locked || !changeable || self.acting.is_busy())
                    .on_change(cx.listener(|row, on: &bool, _, cx| row.switch(*on, cx))),
            );
        if option == LaunchOption::ScreenRefresh {
            row = row.badge(Badge::new(t!("desktop.arknights.experimental")));
        }
        if let Some((tone, text)) = note {
            row = row.note(tone, text);
        }
        row
    }
}
