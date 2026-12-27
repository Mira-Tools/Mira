//! Timing belongs to Steam. A game can count without a controller, and Steam Input
//! itself always creates a Steam session, regardless of the separate timing preference.

use qaqr_core::{
    api::games::{self, SteamTiming},
    task,
};
use qaqr_ui::prelude::*;

use super::SteamPage;
use crate::status::{act, say};

fn text(key: &str) -> String {
    t!(format!("desktop.steamTimer.{key}"))
}

impl SteamPage {
    fn record(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let id = self.game_id.clone();
        let work = task::attempt(move || games::steam_set_timing(&id, enabled));
        act(self, "record", work, |page, _, cx| page.refresh_timing(cx), cx);
    }

    fn manage(&mut self, setup: bool, cx: &mut Context<Self>) {
        let id = self.game_id.clone();
        let work = task::attempt(move || games::steam_use_spacewar(&id, setup));
        act(
            self,
            "spacewar",
            work,
            move |page, answer, cx| {
                if let Some(timing) = answer {
                    page.timing.update(cx, |status, cx| status.publish(timing, cx));
                    say(text(if setup { "configured" } else { "restored" }), cx);
                }
            },
            cx,
        );
    }

    pub(super) fn refresh_timing(&self, cx: &mut Context<Self>) {
        self.timing.update(cx, |status, cx| status.refresh(cx));
    }

    fn shared(&self, timing: &SteamTiming, cx: &mut Context<Self>) -> SettingRow {
        let busy = self.acting.is_busy();
        let row = SettingRow::new("spacewar", text("shared"));
        if !timing.installed && !timing.saved {
            return row.description(text("installHint")).control(
                Button::new("install-spacewar", text("install"))
                    .icon(Lucide::ExternalLink)
                    .loading(self.acting.is("install"))
                    .disabled(busy)
                    .on_click(cx.listener(|page, _, _, cx| {
                        act(page, "install", task::attempt(games::steam_install_spacewar), |_, _, _| {}, cx);
                    })),
            );
        }
        let setup = !timing.saved;
        let hint = match (setup, timing.running) {
            (true, true) => "closeSteam",
            (true, false) => "setupHint",
            (false, _) => "restoreHint",
        };
        row.description(text(hint)).control(
            Button::new("manage-spacewar", text(if setup { "setup" } else { "restore" }))
                .loading(self.acting.is("spacewar"))
                .disabled(busy || timing.running)
                .on_click(cx.listener(move |page, _, _, cx| page.manage(setup, cx))),
        )
    }

    pub(super) fn timer(&self, cx: &mut Context<Self>) -> SettingGroup {
        let status = self.timing.read(cx);
        let mut group = SettingGroup::new(text("title")).children(status.failure());
        let Some(timing) = status.value().cloned() else {
            return group.when(status.is_loading(), |g| g.child(super::placeholder_rows(1)));
        };
        let busy = self.acting.is_busy() || status.is_reading();
        let target =
            if timing.spacewar() { text("sharedHint") } else { t!("desktop.steamTimer.ownHint", id = timing.app_id) };
        let mut row = SettingRow::new("record", text(if timing.steam_input { "alsoRecord" } else { "record" }))
            .description(target)
            .control(
                Switch::new("record-time", timing.record_time)
                    .disabled(busy)
                    .on_change(cx.listener(|page, enabled: &bool, _, cx| page.record(*enabled, cx))),
            );
        let needed = timing.record_time || timing.steam_input;
        if needed && timing.ready && (!timing.steam_input || timing.input_ready) {
            row = row.badge(Badge::new(text("ready")).tone(Tone::Success));
        }
        if let Some(issue) = &timing.issue {
            row = row.note(Tone::Warning, issue.clone());
        } else if needed && timing.configured {
            if !timing.installed {
                row = row.note(Tone::Warning, text("notInstalled"));
            } else if !timing.ready {
                row = row.note(Tone::Info, text(if timing.steam_input { "admin" } else { "signIn" }));
            } else if timing.steam_input && !timing.input_ready {
                row = row.note(Tone::Warning, text("admin"));
            }
        }
        if timing.steam_input {
            group = group.description(text("implicit"));
        }
        group
            .child(row)
            .when(timing.spacewar() && (needed || timing.saved), |group| group.child(self.shared(&timing, cx)))
    }
}
