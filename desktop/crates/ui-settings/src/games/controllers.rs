//! The game chooses how a Steam Controller is read. Only Silver Palace has Sony conversion.

use qaqr_core::{
    api::games::{self, ControllerField, ControllerSettings, ControllerStatus, GameInfo},
    task,
};
use qaqr_ui::prelude::*;

use super::placeholder_rows;
use crate::{
    registry::{Head, SettingsPart, groups},
    status::{Acting, Acts, Status, act},
};

pub struct Controllers {
    id: String,
    status: Entity<Status<ControllerStatus>>,
    acting: Acting,
}

impl Acts for Controllers {
    fn acting(&mut self) -> &mut Acting {
        &mut self.acting
    }
}

fn text(name: &str) -> String {
    t!(format!("desktop.controllers.{name}"))
}

impl Controllers {
    pub fn new(game: &GameInfo, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let id = game.id.clone();
        let status = Status::new(&[], move || games::game_controllers(&id), window, cx);
        Self { id: game.id.clone(), status, acting: Acting::default() }
    }

    fn set(&mut self, field: ControllerField, enabled: bool, cx: &mut Context<Self>) {
        let id = self.id.clone();
        let work = task::attempt(move || games::game_set_controller(&id, field, enabled));
        act(
            self,
            "save",
            work,
            |page, state, cx| {
                page.status.update(cx, |status, cx| status.publish(state, cx));
            },
            cx,
        );
    }

    fn switch(
        &self,
        id: &'static str,
        field: ControllerField,
        enabled: bool,
        managed: bool,
        cx: &mut Context<Self>,
    ) -> SettingRow {
        SettingRow::new(id, text(id)).control(
            Switch::new(id, enabled)
                .disabled(managed || self.acting.is_busy())
                .on_change(cx.listener(move |page, on: &bool, _, cx| page.set(field, *on, cx))),
        )
    }

    fn mode(&self, settings: ControllerSettings, cx: &mut Context<Self>) -> SettingRow {
        let busy = settings.efmr || self.acting.is_busy();
        let choices = Segmented::new("input-mode", settings.steam_input)
            .option(true, text("viaSteam"))
            .disabled(busy)
            .option(false, text("direct"))
            .disabled(busy)
            .on_change(cx.listener(|page, steam: &bool, _, cx| {
                page.set(ControllerField::SteamInput, *steam, cx);
            }));
        SettingRow::new("input", text("input"))
            .description(text(if settings.steam_input { "steamMode" } else { "directMode" }))
            .control(choices)
    }
}

impl SettingsPart for Controllers {
    fn head(&mut self, head: Head, _: &mut Window, cx: &mut Context<Self>) -> Head {
        head.description(text("summary")).action(
            IconButton::new("refresh", Lucide::RefreshCw, text("refresh"))
                .loading(self.acting.is_busy() || self.status.read(cx).is_reading())
                .disabled(self.acting.is_busy() || self.status.read(cx).value().is_some_and(|s| s.settings.efmr))
                .on_click(cx.listener(|page, _, _, cx| page.status.update(cx, |status, cx| status.refresh(cx)))),
        )
    }

    fn shown(&mut self, shown: bool, _: Option<SharedString>, _: &mut Window, cx: &mut Context<Self>) {
        self.acting.clear();
        self.status.update(cx, |status, cx| status.show(shown, cx));
    }
}

impl Render for Controllers {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self.status.read(cx);
        let page = groups().children(self.acting.notice()).children(status.failure());
        let Some(state) = status.value().cloned() else {
            return page.when(status.is_loading(), |page| page.child(placeholder_rows(3)));
        };
        let settings = state.settings;
        let steam = self
            .switch("steam", ControllerField::SteamController, settings.steam_controller, settings.efmr, cx)
            .description(text("steamHint"))
            .disabled(settings.efmr);
        let group = SettingGroup::new("").child(steam).when(settings.efmr || settings.steam_controller, |g| {
            g.child(self.mode(settings, cx).disabled(settings.efmr))
        });
        if settings.efmr {
            return page.child(Notice::new(Tone::Info, text("managed"))).child(group);
        }
        let mut page = page.child(group);
        if let Some(sony) = settings.sony {
            page = page.child(
                SettingGroup::new(text("sony"))
                    .description(text("sonyHint"))
                    .child(self.switch("ds", ControllerField::DualSense, sony.dual_sense, false, cx))
                    .child(
                        self.switch("edge", ControllerField::DualSenseEdge, sony.edge, false, cx)
                            .description(text("edgeHint")),
                    )
                    .when(sony.any(), |group| {
                        let hint = if state.native { "iconsHint" } else { "iconsNeedSpf" };
                        group.child(
                            self.switch("icons", ControllerField::PlayStationIcons, sony.icons, !state.native, cx)
                                .description(text(hint))
                                .disabled(!state.native),
                        )
                    }),
            );
        }
        if let Some(ready) = state.driver_ready {
            let row = SettingRow::new("driver", text("driver")).description(text("driverHint"));
            let row = if ready {
                row.badge(Badge::new(text("driverReady")).tone(Tone::Success))
            } else {
                row.note(Tone::Warning, text("driverMissing")).control(
                    Button::new("driver-site", text("driverSite"))
                        .small()
                        .icon(Lucide::ExternalLink)
                        .on_click(|_, _, cx| cx.open_url("https://github.com/nefarius/ViGEmBus/releases")),
                )
            };
            page = page.child(SettingGroup::new("").child(row));
        }
        let sony = settings.sony.is_some_and(|sony| sony.any());
        if settings.steam_controller && settings.steam_input && sony {
            page = page.child(Notice::new(Tone::Warning, text("mixed")));
        } else if sony || (settings.steam_controller && !settings.steam_input) {
            page = page.child(Notice::new(Tone::Neutral, text("directHint")));
        }
        page
    }
}
