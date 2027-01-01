//! How fast the game runs and what its Mods take of it, and what EFMR writes down.

use std::{sync::Arc, time::Duration};

use qaqr_core::{
    api::efmr::{self, Comparison, Heard, ModNames, Performance},
    error::Result,
    task,
};
use qaqr_ui::prelude::*;
use qaqr_ui_extras::{
    efmr_diagnostics::DiagnosticsPanel,
    performance::{self, Cost},
};

use super::{LOOK, follow, keep, notice, placeholder, said, text};
use crate::{chrome, say, state::OverlayState, view::Page};

/// Mods that are listed, the most expensive first.
const LISTED: usize = 8;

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

    fn costs(&self, perf: &Performance) -> Option<SettingGroup> {
        let costs = perf.packs.iter().map(|load| Cost { name: self.name(&load.path).into(), ms: load.ms });
        let bars = performance::costs("costs", costs, LISTED, px(150.)).filter(|_| !perf.hidden)?;
        Some(performance::ranked(text("perf.costs"), text("perf.costsHint"), bars))
    }

    fn comparison(&self, compare: &Comparison, tokens: &Tokens, cx: &mut Context<Self>) -> SettingGroup {
        let start = Button::new("compare", text("perf.compareAction")).loading(self.comparing).on_click(cx.listener(
            |this, _, window, cx| {
                this.comparing = true;
                this.send(efmr::compare, |this| this.comparing = false, window, cx);
            },
        ));
        SettingGroup::new(text("perf.compare"))
            .child(SettingRow::new("compare", text("perf.compareTitle")).description(text("perf.compareHint")).control(start))
            .children(performance::comparison(compare, tokens))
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
            .child(performance::numbers(&perf, text("perf.mods"), &tokens))
            .children(self.costs(&perf))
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
