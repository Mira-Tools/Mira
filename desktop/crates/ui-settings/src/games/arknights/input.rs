//! The cursor, the mouse, the window of Arknights, and what it does while another one is in front.

use qaqr_core::{
    api::arknights::{LaunchOption, arknights_background_fps, arknights_set_background_fps},
    task,
};
use qaqr_ui::prelude::*;

use super::OptionRow;
use crate::{
    registry::{Head, SettingsPart, groups},
    status::{Acting, Acts, Status, act, say},
};

/// Pictures a second while another window is in front, apart from the game's own.
const RATES: [u32; 4] = [60, 30, 15, 5];

pub struct InputPage {
    mouse: [Entity<OptionRow>; 2],
    window: [Entity<OptionRow>; 2],
    rate: Entity<Status<Option<u32>>>,
    acting: Acting,
}

impl Acts for InputPage {
    fn acting(&mut self) -> &mut Acting {
        &mut self.acting
    }
}

impl InputPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut row = |option| cx.new(|cx| OptionRow::new(option, window, cx));
        let mouse = [row(LaunchOption::Cursor), row(LaunchOption::Mouse)];
        let rows = [row(LaunchOption::Window), row(LaunchOption::ScreenRefresh)];
        let rate = Status::new(&[], || Ok(arknights_background_fps()), window, cx);
        Self { mouse, window: rows, rate, acting: Acting::default() }
    }

    fn rows(&self) -> impl Iterator<Item = &Entity<OptionRow>> {
        self.mouse.iter().chain(&self.window)
    }

    fn set_rate(&mut self, rate: u32, cx: &mut Context<Self>) {
        let rate = Some(rate).filter(|rate| *rate > 0);
        let done = move |page: &mut Self, (), cx: &mut Context<Self>| {
            page.rate.update(cx, |status, cx| status.publish(rate, cx));
            say(t!("arknights.backgroundFps.saved"), cx);
        };
        act(self, "rate", task::attempt(move || arknights_set_background_fps(rate)), done, cx);
    }

    fn rate_row(&self, cx: &mut Context<Self>) -> SettingRow {
        let known = self.rate.read(cx).value().copied();
        let mut choice = Select::new("rate", known.map(|rate| rate.unwrap_or(0)))
            .option(0, t!("arknights.backgroundFps.own"))
            .locked(known.is_none() || self.acting.is_busy());
        for rate in RATES {
            choice = choice.option(rate, t!("arknights.backgroundFps.rate", rate = rate));
        }
        SettingRow::new("background-fps", t!("arknights.backgroundFps.label"))
            .description(t!("arknights.backgroundFps.hint"))
            .control(choice.on_change(cx.listener(|page, rate: &u32, _, cx| page.set_rate(*rate, cx))))
    }
}

impl SettingsPart for InputPage {
    fn head(&mut self, head: Head, _: &mut Window, cx: &mut Context<Self>) -> Head {
        head.action(IconButton::new("refresh", Lucide::RefreshCw, t!("arknights.launchOption.refresh")).on_click(
            cx.listener(|page, _, _, cx| {
                for row in page.rows() {
                    row.update(cx, |row, cx| row.show(true, cx));
                }
            }),
        ))
    }

    fn shown(&mut self, shown: bool, _: Option<SharedString>, _: &mut Window, cx: &mut Context<Self>) {
        self.acting.clear();
        self.rate.update(cx, |rate, cx| rate.show(shown, cx));
        for row in self.rows() {
            row.update(cx, |row, cx| row.show(shown, cx));
        }
    }
}

impl Render for InputPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        groups()
            .children(self.acting.notice())
            .child(SettingGroup::new(t!("arknights.cursor.title")).children(self.mouse.clone()))
            .child(
                SettingGroup::new(t!("arknights.window.title")).children(self.window.clone()).child(self.rate_row(cx)),
            )
    }
}
