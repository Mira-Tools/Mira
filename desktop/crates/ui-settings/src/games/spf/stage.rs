//! Other characters at the player's side. They are called, placed and posed in the in-game window; here is what holds
//! for all of them, and who is there.

use qaqr_core::{
    api::spf::{self, Arrival, Guest, Roster, SpfField, SpfFile, StageCommand, StageState},
    task,
};
use qaqr_ui::{looks, prelude::*};

use super::state::{Asks, Spf, text};
use crate::{
    registry::{Head, SettingsPart, groups},
    rows::Rows,
};

pub struct StagePage {
    spf: Entity<Spf>,
    roster: Roster,
}

impl StagePage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { spf: Spf::of(window, cx), roster: Roster::default() }
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let Ok(roster) = task::attempt(|| Ok(spf::roster())).await else { return };
            let _ = this.update(cx, |this, cx| {
                this.roster = roster;
                cx.notify();
            });
        })
        .detach();
    }

    fn command(&self, command: StageCommand) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let spf = self.spf.downgrade();
        move |_, _, cx| {
            let command = command.clone();
            let _ = spf.update(cx, |spf, cx| spf.stage(command, cx));
        }
    }

    fn guest(&self, guest: &Guest, tokens: &Tokens) -> impl IntoElement + use<> {
        let performer = self.roster.find(guest.pawn);
        let name = performer.map_or_else(|| text("stage.unknown"), |performer| performer.name.clone());
        let outfit = performer.zip(guest.skin).and_then(|(performer, skin)| performer.outfit(skin));
        let (note, color) = match (guest.state, &guest.problem) {
            (Some(Arrival::Failed), problem) => {
                let reason = problem.as_deref().map(spf::said::looks).unwrap_or_default();
                (Some(t!("desktop.spf.stage.failed", reason = reason)), tokens.warning)
            }
            (Some(Arrival::Pending), _) => (Some(text("stage.pending")), tokens.fg3),
            _ => (outfit.map(|outfit| outfit.name.clone()), tokens.fg3),
        };
        let (symbol, label) = match guest.hidden {
            true => (Lucide::EyeOff, "stage.show"),
            false => (Lucide::Eye, "stage.hide"),
        };
        let id = |part: &'static str| (part, guest.id as usize);
        div()
            .id(id("guest"))
            .min_h(px(60.))
            .py(px(10.))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(looks::face(performer.and_then(|one| one.cover.as_ref()), &name, px(40.), radius::CONTROL, tokens))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().child(name))
                    .children(note.map(|note| div().truncate().text_size(text::SMALL).text_color(color).child(note))),
            )
            .child(
                IconButton::new(id("hide"), symbol, text(label))
                    .disabled(!guest.is_there())
                    .on_click(self.command(StageCommand::Hide { guest: guest.id, hidden: !guest.hidden })),
            )
            .child(
                IconButton::new(id("dismiss"), Lucide::X, text("stage.dismiss"))
                    .on_click(self.command(StageCommand::Dismiss(Some(guest.id)))),
            )
    }

    fn guests(&self, state: Option<&StageState>, cx: &App) -> SettingGroup {
        let tokens = cx.tokens().clone();
        let group = SettingGroup::new(text("stage.guests"));
        let quiet = |words: String| div().py(px(12.)).text_color(tokens.fg3).child(words);
        let Some(state) = state else { return group.child(quiet(text("stage.notRunning"))) };
        if state.guests.is_empty() {
            return group.child(quiet(text("stage.callHint")));
        }
        group
            .action(
                Button::new("dismiss-all", text("stage.dismissAll"))
                    .small()
                    .ghost()
                    .icon(Lucide::UsersRound)
                    .on_click(self.command(StageCommand::Dismiss(None))),
            )
            .children(state.guests.iter().map(|guest| self.guest(guest, &tokens)).collect::<Vec<_>>())
    }

    fn settings(&self, rows: &Rows<Spf>) -> SettingGroup {
        let dance = SettingRow::new("dance", text("stage.dance")).description(text("stage.danceHint")).control(
            Button::new("open-motion", text("stage.openMotion"))
                .small()
                .icon(Lucide::Music)
                .on_click(|_, _, cx| session::open(Route::GameSettings(Some("spf-motion".into())), cx)),
        );
        SettingGroup::new("")
            .child(rows.slider(SpfField::StageMost, [1., 8., 1.], text("stage.people")))
            .child(rows.switch(SpfField::StageFollowPhoto))
            .child(dance)
    }
}

impl SettingsPart for StagePage {
    fn head(&mut self, head: Head, _: &mut Window, cx: &mut Context<Self>) -> Head {
        Spf::bar(&self.spf, head, "stage", cx)
    }

    fn shown(&mut self, shown: bool, _: Option<SharedString>, _: &mut Window, cx: &mut Context<Self>) {
        self.spf.update(cx, |spf, cx| spf.show_and_ask(shown, Asks::Stage, cx));
        if shown {
            self.read(cx);
        }
    }
}

impl Render for StagePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(instead) = Spf::instead(&self.spf, cx) {
            return groups().child(instead);
        }
        let spf = self.spf.read(cx);
        let state = spf.live().and_then(|live| live.stage.clone());
        let Some(settings) = spf.held(cx).map(|held| held.settings.clone()) else { return groups() };
        let blocked = state.as_ref().and_then(|state| state.blocked.as_deref());
        let page = groups()
            .children(Spf::notes(&self.spf, &[SpfFile::Stage], cx))
            .child(SettingGroup::new("").children(Spf::master(&self.spf, SpfField::Stage, blocked, cx)));
        if !settings.is_on(SpfField::Stage) {
            return page;
        }
        let rows = Rows::new(&self.spf, &settings, "stage");
        page.child(self.settings(&rows)).child(self.guests(state.as_ref(), cx))
    }
}
