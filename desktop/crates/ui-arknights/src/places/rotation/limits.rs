//! When an entry may take its turn: hours of the day and days of the week.

use qaqr_core::api::arknights_sets::{self as api, Entry, Hours, Pool};
use qaqr_ui::prelude::*;

use super::pools::change;

const DAYS: std::ops::RangeInclusive<u8> = 1..=7;

fn day(number: u8) -> String {
    t!(format!("desktop.ark.rotation.days.{number}"))
}

/// 「22:00 到 6:00 · 周五、周六」, nothing for an entry without limits.
pub(super) fn describe(entry: &Entry) -> Option<String> {
    let hours = entry.hours.map(|Hours { from, to }| t!("desktop.ark.rotation.hoursText", from = from, to = to));
    let days: Vec<_> = entry.days.iter().map(|number| day(*number)).collect();
    let days = (!days.is_empty()).then(|| days.join(&t!("common.listSeparator")));
    let all: Vec<_> = hours.into_iter().chain(days).collect();
    (!all.is_empty()).then(|| all.join(" · "))
}

struct Form {
    hours: Option<Hours>,
    days: Vec<u8>,
}

impl Form {
    fn hour(&self, id: &'static str, chosen: u8, set: fn(&mut Hours, u8), cx: &mut Context<Self>) -> Select<u8> {
        let select = (0..24).fold(Select::new(id, chosen).width(px(96.)), |select, hour| {
            select.option(hour, format!("{hour}:00"))
        });
        select.on_change(cx.listener(move |this, hour: &u8, _, cx| {
            if let Some(hours) = &mut this.hours {
                set(hours, *hour);
                cx.notify();
            }
        }))
    }
}

impl Render for Form {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = cx.tokens().clone();
        let hours = self.hours.map(|hours| {
            let from = self.hour("from", hours.from, |hours, hour| hours.from = hour, cx);
            let to = self.hour("to", hours.to, |hours, hour| hours.to = hour, cx);
            let night = (hours.to <= hours.from).then(|| {
                div().text_size(text::SMALL).text_color(tokens.fg3).child(t!("desktop.ark.rotation.overnight"))
            });
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(from)
                .child(t!("desktop.ark.rotation.until"))
                .child(to)
                .children(night)
        });
        let days = chips().children(DAYS.map(|number| {
            Chip::new(usize::from(number), day(number)).selected(self.days.contains(&number)).on_click(cx.listener(
                move |this, _, _, cx| {
                    if this.days.contains(&number) {
                        this.days.retain(|other| *other != number);
                    } else {
                        this.days.push(number);
                        this.days.sort_unstable();
                    }
                    cx.notify();
                },
            ))
        }));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(SettingRow::new("limit", t!("desktop.ark.rotation.hours")).control(
                Switch::new("limit-value", self.hours.is_some()).on_change(cx.listener(|this, on: &bool, _, cx| {
                    this.hours = on.then_some(Hours { from: 18, to: 6 });
                    cx.notify();
                })),
            ))
            .children(hours)
            .child(Labeled::new(t!("desktop.ark.rotation.onDays"), days))
    }
}

/// Asks when an entry of a pool may take its turn.
pub(super) fn ask(pool: Pool, entry: &Entry, title: SharedString, window: &mut Window, cx: &mut App) {
    let (id, hours, days) = (entry.id.clone(), entry.hours, entry.days.clone());
    let form = cx.new(|_| Form { hours, days });
    let chosen = form.clone();
    Dialog::new(t!("desktop.ark.rotation.limits"))
        .subtitle(title)
        .small()
        .body(form)
        .buttons(move |_, cx| {
            let form = chosen.read(cx);
            let mut pool = pool.clone();
            if let Some(entry) = pool.entries.iter_mut().find(|entry| entry.id == id) {
                entry.hours = form.hours;
                // Every day is no limit.
                entry.days = if form.days.len() == DAYS.count() { Vec::new() } else { form.days.clone() };
            }
            vec![
                DialogButton::cancel(),
                DialogButton::new(t!("common.actions.save")).primary().on_click(move |window, cx| {
                    let pool = pool.clone();
                    change(move || api::arknights_save_pool(pool).map(drop), window, cx);
                }),
            ]
        })
        .open(window, cx);
}
