//! How the game and SPF run: frames, what SPF and each Mod cost, and what is wrong with Mods.

use qaqr_core::{
    api::spf::{self, Cost, Perf},
    task,
};
use qaqr_ui::{chart::LineChart, prelude::*};
use qaqr_ui_library::spf::{Finding, findings};

use super::{Link, Spf, placeholder, text};
use crate::{chrome, say, state::OverlayState};

/// Costs that are shown, the highest first.
const COSTS: usize = 6;
/// Errors that are shown before the list is opened.
const ERRORS: usize = 4;

pub struct DiagnosticsPage {
    state: Entity<OverlayState>,
    spf: Entity<Spf>,
    exporting: bool,
}

/// A feature under the name of its page, a Mod under its own.
fn cost_name(name: &str) -> String {
    match name {
        "view" => text("pages.camera"),
        "motion" => text("pages.motion"),
        "media" => text("panel.media"),
        "inspect" => text("pages.inspect"),
        name => name.to_owned(),
    }
}

impl DiagnosticsPage {
    pub fn new(state: Entity<OverlayState>, spf: Entity<Spf>, cx: &mut Context<Self>) -> Self {
        cx.observe(&spf, |_, _, cx| cx.notify()).detach();
        Self { state, spf, exporting: false }
    }

    fn performance(perf: &Perf, tokens: &Tokens) -> SettingGroup {
        let stat = |label: String, value: String| {
            div()
                .flex_1()
                .min_w(px(84.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().text_size(text::SMALL).text_color(tokens.fg3).child(label))
                .child(div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).child(value))
        };
        let stats = div()
            .py(px(10.))
            .flex()
            .flex_wrap()
            .gap(px(12.))
            .child(stat(text("diagnostics.fps"), format!("{:.0}", perf.fps)))
            .children(perf.shown.map(|shown| stat(text("diagnostics.shownFps"), format!("{shown:.0}"))))
            .child(stat(text("diagnostics.low1"), format!("{:.0}", perf.low1)))
            .child(stat("SPF".into(), format!("{:.2} ms", perf.spf_ms)));
        let chart = (perf.history.len() > 1).then(|| {
            let labels = vec![SharedString::default(); perf.history.len()];
            div().h(px(120.)).child(
                LineChart::new("frames", labels)
                    .series(text("diagnostics.frame"), perf.history.clone())
                    .format(|value| format!("{value:.1} ms")),
            )
        });
        let mut costs: Vec<&Cost> = perf.mods.iter().chain(&perf.features).filter(|cost| cost.ms >= 0.005).collect();
        costs.sort_by(|a, b| b.ms.total_cmp(&a.ms));
        let ranks = (!costs.is_empty()).then(|| {
            let bars = RankBars::new("costs").name_width(px(120.)).format(|value| format!("{value:.2} ms"));
            costs.iter().take(COSTS).fold(bars, |bars, cost| bars.row(cost_name(&cost.name), cost.ms))
        });
        SettingGroup::new(text("diagnostics.perf")).child(stats).children(chart).children(ranks.map(|ranks| {
            div()
                .pt(px(12.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(div().text_size(text::SMALL).text_color(tokens.fg3).child(text("diagnostics.costs")))
                .child(ranks)
        }))
    }

    fn errors(&self, cx: &App) -> Option<SettingGroup> {
        let spf = self.spf.read(cx);
        let found: Vec<Finding> = spf.errors.as_ref()?.errors.iter().cloned().map(Finding::from).collect();
        let group = SettingGroup::new(text("diagnostics.errors"));
        if found.is_empty() {
            let words = div().py(px(10.)).text_color(cx.tokens().fg3).child(text("diagnostics.noErrors"));
            return Some(group.child(words));
        }
        let more = (found.len() > ERRORS).then(|| {
            div().pt(px(8.)).flex().justify_center().child(
                Button::new("all-errors", t!("desktop.overlay.spf.allErrors", count = found.len()))
                    .on_click(|_, window, cx| qaqr_ui_library::spf::show_errors(window, cx)),
            )
        });
        Some(group.children(findings(&found[..found.len().min(ERRORS)])).children(more))
    }

    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.exporting, true) {
            return;
        }
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let answer = task::attempt(spf::export_diagnostics).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.exporting = false;
                match answer {
                    Ok(_) => say::done(text("diagnostics.exported"), window, cx),
                    Err(error) => say::failed(&error, window, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for DiagnosticsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = cx.tokens().clone();
        let spf = self.spf.read(cx);
        let body = match &spf.link {
            Link::Unknown => placeholder(),
            Link::Absent => {
                EmptyState::new(Lucide::Activity, text("diagnostics.notRunning")).into_any_element()
            }
            Link::Silent(reason) => EmptyState::new(Lucide::Activity, reason.clone()).tone(Tone::Warning).into_any_element(),
            Link::Live(live) => {
                let (status, features) = &**live;
                let mods = status.mods.unwrap_or_default();
                let failures = t!("desktop.spf.diagnostics.failures", count = status.failures);
                let mods = match status.failures {
                    0 => InfoRow::new(text("diagnostics.mods"), mods.to_string()),
                    _ => InfoRow::new(text("diagnostics.mods"), format!("{mods} · {failures}")).tone(Tone::Warning),
                };
                let state = SettingGroup::new("")
                    .child(InfoRow::new(text("diagnostics.version"), status.version.clone().unwrap_or_default()))
                    .child(mods);
                let (perf, notice) = (spf.perf.clone(), spf.notice("perf"));
                let export = features.has("diagnostics").then(|| {
                    SettingGroup::new("").child(
                        SettingRow::new("export", text("diagnostics.export")).description(text("diagnostics.exportHint")).control(
                            Button::new("export", text("diagnostics.exportAction"))
                                .loading(self.exporting)
                                .on_click(cx.listener(|this, _, window, cx| this.export(window, cx))),
                        ),
                    )
                });
                div()
                    .flex()
                    .flex_col()
                    .gap(px(18.))
                    .children(notice)
                    .child(state)
                    .children(perf.map(|perf| Self::performance(&perf, &tokens)))
                    .children(self.errors(cx))
                    .children(export)
                    .into_any_element()
            }
        };
        chrome::page("spf-diagnostics", Lucide::Activity, t!("desktop.efmr.diagnostics.short"), body, &self.state, cx)
    }
}
