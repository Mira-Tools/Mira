//! Outfits the characters show on this PC alone.

use std::{collections::HashMap, time::Duration};

use qaqr_core::{
    api::spf::{self, Performer, Roster, SpfField, SpfFile, SpfSettings},
    task,
};
use qaqr_ui::{looks, prelude::*};

use super::state::{Asks, Spf, text};
use crate::registry::{Head, SettingsPart, groups};

/// While the game still looks for its characters.
const AGAIN: Duration = Duration::from_secs(2);

pub struct SkinsPage {
    spf: Entity<Spf>,
    roster: Option<Roster>,
    shown: bool,
    reading: bool,
    /// The running game had a stage the last time.
    was_live: bool,
}

impl SkinsPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let spf = Spf::of(window, cx);
        cx.observe(&spf, |page: &mut Self, spf, cx| {
            // The game knows its characters itself once it runs.
            let live = spf.read(cx).can("stage");
            if page.shown && live != page.was_live {
                page.was_live = live;
                page.read(cx);
            }
        })
        .detach();
        Self { spf, roster: None, shown: false, reading: false, was_live: false }
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.reading, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                let roster = task::attempt(|| Ok(spf::roster())).await.ok();
                let scanning = this.update(cx, |this, cx| {
                    this.roster = roster.or(this.roster.take());
                    this.reading = this.shown && this.roster.as_ref().is_some_and(|roster| roster.scanning);
                    cx.notify();
                    this.reading
                });
                if !scanning.unwrap_or(false) {
                    break;
                }
                cx.background_executor().timer(AGAIN).await;
            }
        })
        .detach();
    }

    /// `problem` is why the outfit does not show.
    fn person(&self, performer: &Performer, settings: &SpfSettings, problem: Option<&str>, tokens: &Tokens) -> impl IntoElement + use<> {
        let pawn = performer.pawn;
        let spf = self.spf.downgrade();
        let locked = settings.protected(SpfFile::Stage).is_some();
        let pick = move |skin: Option<i64>, _: &mut Window, cx: &mut App| {
            let _ = spf.update(cx, |spf, cx| spf.wear(vec![(pawn.to_string(), skin)], cx));
        };
        div()
            .id(("performer", pawn as u64))
            .min_h(px(60.))
            .py(px(10.))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(looks::face(performer.cover.as_ref(), &performer.name, px(40.), radius::CONTROL, tokens))
            .child(div().w(px(120.)).flex_none().truncate().child(performer.name.clone()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(looks::outfits(performer, settings.wear.get(&pawn).copied(), locked, pick))
                    .children(problem.map(|problem| {
                        div().text_size(text::SMALL).text_color(tokens.warning).child(problem.to_owned())
                    })),
            )
    }

    fn people(&self, roster: &Roster, settings: &SpfSettings, problems: &HashMap<i64, String>, cx: &App) -> SettingGroup {
        let tokens = cx.tokens().clone();
        let group = SettingGroup::new(text("skins.characters"));
        if roster.performers.is_empty() {
            let (words, hint) =
                if roster.scanning { ("skins.scanning", None) } else { ("skins.empty", Some(text("skins.emptyHint"))) };
            let empty = EmptyState::new(Lucide::Shirt, text(words));
            return group.child(match hint {
                Some(hint) => empty.detail(hint),
                None => empty,
            });
        }
        let dressed: Vec<i64> = settings.wear.keys().copied().collect();
        let (choosing, others): (Vec<_>, Vec<_>) = roster.performers.iter().partition(|one| one.has_choice());
        let group = if roster.live { group } else { group.description(text("skins.old")) };
        let group = match dressed.is_empty() {
            true => group,
            false => {
                let spf = self.spf.downgrade();
                group.action(Button::new("all-back", text("skins.backAll")).small().ghost().icon(Lucide::Undo2).on_click(
                    move |_, _, cx| {
                        let changes = dressed.iter().map(|pawn| (pawn.to_string(), None)).collect();
                        let _ = spf.update(cx, |spf, cx| spf.wear(changes, cx));
                    },
                ))
            }
        };
        let rest = (!others.is_empty()).then(|| {
            let words = t!("desktop.spf.skins.onlyOwn", count = others.len());
            div().py(px(12.)).text_size(text::SMALL).text_color(tokens.fg3).child(words)
        });
        let choosing = choosing.into_iter().map(|one| self.person(one, settings, problems.get(&one.pawn).map(String::as_str), &tokens));
        group.children(choosing.collect::<Vec<_>>()).children(rest)
    }
}

impl SettingsPart for SkinsPage {
    fn head(&mut self, head: Head, _: &mut Window, cx: &mut Context<Self>) -> Head {
        Spf::bar(&self.spf, head, "skins", cx)
    }

    fn shown(&mut self, shown: bool, _: Option<SharedString>, _: &mut Window, cx: &mut Context<Self>) {
        self.shown = shown;
        self.spf.update(cx, |spf, cx| spf.show_and_ask(shown, Asks::Stage, cx));
        if shown {
            self.read(cx);
        }
    }
}

impl Render for SkinsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(instead) = Spf::instead(&self.spf, cx) {
            return groups().child(instead);
        }
        let spf = self.spf.read(cx);
        let Some(settings) = spf.held(cx).map(|held| held.settings.clone()) else { return groups() };
        let on = settings.is_on(SpfField::Skins);
        let problems = spf.live().map(|live| live.outfit_problems.clone()).unwrap_or_default();
        let page = groups()
            .children(Spf::notes(&self.spf, &[SpfFile::Stage], cx))
            .child(SettingGroup::new("").children(Spf::master(&self.spf, SpfField::Skins, None, cx)));
        match &self.roster {
            _ if !on => page,
            Some(roster) => page.child(self.people(roster, &settings, &problems, cx)),
            None => page.child(super::super::placeholder_rows(5)),
        }
    }
}
