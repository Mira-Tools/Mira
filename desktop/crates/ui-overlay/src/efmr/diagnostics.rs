//! How fast the game runs and what its Mods take of it, and what EFMR writes down.

use std::{sync::Arc, time::Duration};

use qaqr_core::{
    api::efmr::{self, CompareState, Comparison, FrameTimes, Heard, ModNames, Performance},
    error::Result,
    task,
};
use qaqr_ui::prelude::*;
use qaqr_ui_extras::efmr_diagnostics::DiagnosticsPanel;

use super::{LOOK, follow, keep, notice, placeholder, said, text};
use crate::{chrome, say, state::OverlayState, view::Page};

/// Mods that are listed, the most expensive first.
const LISTED: usize = 8;
/// More than this part of the memory in use makes the game load again and again.
const FULL: f64 = 0.95;
/// A hitch of longer ago says little about now.
const RECENT: f64 = 60.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Part {
    #[default]
    Performance,
    Log,
}

pub struct DiagnosticsPage {
    state: Entity<OverlayState>,
    part: Part,
    panel: Entity<DiagnosticsPanel>,
    perf: Option<Heard<Performance>>,
    names: Arc<ModNames>,
    /// The panel in the game is being switched, or the comparison runs.
    switching: bool,
    comparing: bool,
    revision: u64,
    _follow: Task<()>,
}

fn stat(label: String, value: String, tokens: &Tokens) -> Div {
    div()
        .flex_1()
        .min_w(px(84.))
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(div().text_size(text::SMALL).text_color(tokens.fg3).child(label))
        .child(div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).child(value))
}

impl DiagnosticsPage {
    pub fn new(state: Entity<OverlayState>, cx: &mut Context<Self>) -> Self {
        let wanted = |this: &Self, cx: &App| {
            let is_open = this.state.read(cx).open_page() == Some(Page::Diagnostics);
            (is_open && this.part == Part::Performance && !this.comparing).then_some(this.revision)
        };
        let mut this = Self {
            state,
            part: Part::default(),
            panel: DiagnosticsPanel::shared(cx),
            perf: None,
            names: Arc::default(),
            switching: false,
            comparing: false,
            revision: 0,
            _follow: follow(wanted, efmr::performance, Self::receive, cx),
        };
        this.read(cx);
        this
    }

    /// The page was opened.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        self.panel.update(cx, |panel, cx| panel.refresh(cx));
        cx.spawn(async move |this, cx| {
            let names = task::attempt(|| Ok(efmr::mod_names())).await;
            let _ = this.update(cx, |this, cx| {
                this.names = Arc::new(names.unwrap_or_default());
                cx.notify();
            });
        })
        .detach();
    }

    fn receive(&mut self, answer: Heard<Performance>, cx: &mut Context<Self>) -> Duration {
        keep(&mut self.perf, answer);
        cx.notify();
        LOOK
    }

    fn send(
        &mut self,
        work: impl FnOnce() -> Result<Performance> + Send + 'static,
        ended: impl FnOnce(&mut Self) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.revision += 1;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let answer = task::attempt(work).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.revision += 1;
                ended(this);
                match answer {
                    Ok(perf) => this.perf = Some(Heard::Said(perf)),
                    Err(error) => say::failed(&error, window, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn name(&self, path: &str) -> String {
        let Some(name) = self.names.of(path) else { return path.to_owned() };
        [name.name, name.part].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" / ")
    }

    fn numbers(&self, perf: &Performance, tokens: &Tokens) -> SettingGroup {
        let times = perf.times;
        if times.frames == 0 {
            return SettingGroup::new("").child(div().py(px(14.)).flex().justify_center().child(Spinner::new().color(tokens.accent_text)));
        }
        let stats = div()
            .py(px(10.))
            .flex()
            .flex_wrap()
            .gap(px(12.))
            .child(stat(text("perf.fps"), format!("{:.0}", times.fps), tokens))
            .child(stat(text("perf.low1"), format!("{:.0}", times.low1), tokens))
            .child(stat(text("perf.frame"), format!("{:.1} ms", times.median), tokens));
        let memory = perf.memory;
        let used = if memory.budget > 0. { memory.usage / memory.budget } else { 0. };
        let gigabytes = |mebibytes: f64| format!("{:.1}", mebibytes / 1024.);
        let memory = (memory.budget > 0.).then(|| {
            let words = t!("desktop.efmr.perf.memoryOf", used = gigabytes(memory.usage), all = gigabytes(memory.budget));
            InfoRow::new(text("perf.memory"), words).tone(if used > FULL { Tone::Warning } else { Tone::Neutral })
        });
        let hitch = perf.hitch.filter(|hitch| hitch.ago < RECENT);
        let hitch = match hitch {
            Some(hitch) => t!("desktop.efmr.perf.hitchAgo", ms = format!("{:.0}", hitch.ms), seconds = format!("{:.0}", hitch.ago)),
            None => text("perf.noHitch"),
        };
        let mods = if perf.hidden { text("perf.modsHidden") } else { format!("{:.2} ms", perf.mods.ms) };
        SettingGroup::new("")
            .child(stats)
            .children(memory)
            .child(InfoRow::new(text("perf.hitch"), hitch))
            .child(InfoRow::new(text("perf.mods"), mods))
    }

    fn costs(&self, perf: &Performance, tokens: &Tokens) -> Option<SettingGroup> {
        let mut costs: Vec<_> = perf.packs.iter().filter(|load| load.ms >= 0.005).collect();
        costs.sort_by(|a, b| b.ms.total_cmp(&a.ms));
        costs.truncate(LISTED);
        (!costs.is_empty() && !perf.hidden).then(|| {
            let bars = RankBars::new("costs").name_width(px(150.)).format(|value| format!("{value:.2} ms"));
            let bars = costs.into_iter().fold(bars, |bars, load| bars.row(self.name(&load.path), load.ms));
            SettingGroup::new(text("perf.costs")).child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(div().text_size(text::SMALL).text_color(tokens.fg3).child(text("perf.costsHint")))
                    .child(bars),
            )
        })
    }

    fn results(shown: FrameTimes, hidden: FrameTimes, tokens: &Tokens) -> Div {
        let line = |label: String, values: [String; 2]| {
            let [with, without] = values;
            div()
                .h(px(32.))
                .flex()
                .items_center()
                .child(div().flex_1().min_w_0().truncate().text_color(tokens.fg2).child(label))
                .child(div().w(px(92.)).text_right().child(with))
                .child(div().w(px(92.)).text_right().child(without))
        };
        let both = |value: fn(&FrameTimes) -> f64, digits: usize| [shown, hidden].map(|times| format!("{:.digits$}", value(&times)));
        let more = shown.average - hidden.average;
        let words = match more {
            more if more.abs() < 0.05 => text("perf.same"),
            more if more > 0. => t!("desktop.efmr.perf.slower", ms = format!("{more:.1}")),
            more => t!("desktop.efmr.perf.faster", ms = format!("{:.1}", -more)),
        };
        div()
            .pb(px(8.))
            .flex()
            .flex_col()
            .child(line(String::new(), [text("perf.withMods"), text("perf.withoutMods")]).text_size(text::SMALL).text_color(tokens.fg3))
            .child(line(text("perf.fps"), both(|times| times.fps, 0)))
            .child(line(text("perf.low1"), both(|times| times.low1, 0)))
            .child(line(text("perf.frameMs"), both(|times| times.average, 1)))
            .child(div().pt(px(4.)).text_color(tokens.fg2).child(words))
    }

    fn comparison(&self, compare: &Comparison, tokens: &Tokens, cx: &mut Context<Self>) -> SettingGroup {
        let start = Button::new("compare", text("perf.compareAction")).loading(self.comparing).on_click(cx.listener(
            |this, _, window, cx| {
                this.comparing = true;
                this.send(efmr::compare, |this| this.comparing = false, window, cx);
            },
        ));
        let results = match (compare.state, compare.shown, compare.hidden) {
            (CompareState::Done, Some(shown), Some(hidden)) => Some(Self::results(shown, hidden, tokens).into_any_element()),
            (CompareState::Stopped, ..) => {
                let reason = compare.reason.as_deref().unwrap_or_default();
                let known = format!("desktop.efmr.perf.ended.{reason}");
                let words = if qaqr_core::i18n::exists(&known) { t!(known) } else { text("perf.ended.other") };
                Some(div().pb(px(8.)).child(Notice::new(Tone::Info, words)).into_any_element())
            }
            _ => None,
        };
        SettingGroup::new(text("perf.compare"))
            .child(SettingRow::new("compare", text("perf.compareTitle")).description(text("perf.compareHint")).control(start))
            .children(results)
    }

    fn performance(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = cx.tokens().clone();
        let Some(perf) = said(&self.perf).cloned() else {
            return match &self.perf {
                None | Some(Heard::Busy) => placeholder(),
                Some(Heard::Absent) => EmptyState::new(Lucide::Activity, text("session.absent")).detail(text("perf.absentHint")).into_any_element(),
                Some(Heard::Old) => EmptyState::new(Lucide::CircleArrowUp, text("session.old")).into_any_element(),
                other => div().children(notice(other)).into_any_element(),
            };
        };
        let panel = SettingRow::new("panel", text("perf.panel")).description(text("perf.panelHint")).control(
            Switch::new("panel", perf.panel).disabled(self.switching).on_change(cx.listener(|this, on: &bool, window, cx| {
                let on = *on;
                this.switching = true;
                this.send(move || efmr::show_panel(on), |this| this.switching = false, window, cx);
            })),
        );
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(self.numbers(&perf, &tokens))
            .children(self.costs(&perf, &tokens))
            .child(self.comparison(&perf.compare, &tokens, cx))
            .child(SettingGroup::new("").child(panel))
            .into_any_element()
    }
}

impl Render for DiagnosticsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let parts = Segmented::new("diagnostics-part", self.part)
            .option(Part::Performance, text("perf.title"))
            .option(Part::Log, text("perf.log"))
            .on_change(cx.listener(|this, part: &Part, _, cx| {
                this.part = *part;
                cx.notify();
            }));
        let content = match self.part {
            Part::Performance => self.performance(cx),
            Part::Log => self.panel.clone().into_any_element(),
        };
        let body = div().flex().flex_col().gap(px(14.)).child(div().flex().child(parts)).child(content).into_any_element();
        chrome::page("efmr-diagnostics", Lucide::Activity, t!("desktop.efmr.diagnostics.short"), body, &self.state, cx)
    }
}
