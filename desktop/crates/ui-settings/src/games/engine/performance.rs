//! What the engine, each Mod and each script take of a frame, and the same scene with the Mods and without them. The game
//! only measures while it is asked, so that is up to the player.

use std::{sync::Arc, time::Duration};

use qaqr_core::{
    api::{
        efmr::{Heard, Performance},
        engine::{self, CompareState, EngineStatus, ModNames},
    },
    task,
};
use qaqr_ui::prelude::*;
use qaqr_ui_extras::performance::{self as shared, Cost};

use super::state::{Engine, text};
use crate::registry::groups;

pub const COMMAND: &str = "perf";
const LOOK: Duration = Duration::from_secs(1);
const MODS: usize = 12;
const SCRIPTS: usize = 8;
/// The parts of the engine's work in the order of a frame.
const STAGES: [&str; 6] = ["draws", "dispatches", "uploads", "resources", "shaders", "present"];

pub struct PerformancePart {
    engine: Entity<Engine>,
    perf: Option<Performance>,
    names: Arc<ModNames>,
    shown: bool,
    /// The player wants to see it.
    on: bool,
    looking: bool,
    comparing: bool,
    /// Scripts and the parts of the engine's work show.
    more: bool,
}

impl PerformancePart {
    pub fn new(engine: Entity<Engine>, cx: &mut Context<Self>) -> Self {
        cx.observe(&engine, |part: &mut Self, engine, cx| {
            if !engine.read(cx).can(COMMAND) {
                (part.perf, part.on) = (None, false);
            }
            cx.notify();
        })
        .detach();
        Self {
            engine,
            perf: None,
            names: Arc::default(),
            shown: false,
            on: false,
            looking: false,
            comparing: false,
            more: false,
        }
    }

    pub fn is_offered(status: &EngineStatus, engine: &Engine) -> bool {
        status.support.perf || engine.can(COMMAND)
    }

    pub fn show(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.shown = shown;
        self.look(cx);
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        if !(self.on && self.shown) || std::mem::replace(&mut self.looking, true) {
            return;
        }
        let game_id = self.engine.read(cx).game_id.clone();
        cx.spawn(async move |this, cx| {
            let id = game_id.clone();
            let names = task::attempt(move || Ok(engine::mod_names(&id))).await.unwrap_or_default();
            let _ = this.update(cx, |this, _| this.names = Arc::new(names));
            loop {
                let Ok(wanted) = this.read_with(cx, |this: &Self, _| !this.comparing) else { break };
                let id = game_id.clone();
                let answer = match wanted {
                    true => task::attempt(move || Ok(engine::performance(&id))).await.ok(),
                    false => None,
                };
                let go_on = this.update(cx, |this, cx| {
                    match answer {
                        Some(Heard::Said(perf)) if !this.comparing => this.perf = Some(perf),
                        Some(Heard::Absent | Heard::Old) => (this.perf, this.on) = (None, false),
                        _ => {}
                    }
                    this.looking = this.on && this.shown;
                    cx.notify();
                    this.looking
                });
                if !go_on.unwrap_or(false) {
                    break;
                }
                cx.background_executor().timer(LOOK).await;
            }
        })
        .detach();
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        self.on = !self.on;
        if !self.on && self.perf.as_ref().is_some_and(|perf| perf.compare.state != CompareState::Done) {
            self.perf = None;
        }
        self.look(cx);
        cx.notify();
    }

    fn compare(&mut self, cx: &mut Context<Self>) {
        self.comparing = true;
        let game_id = self.engine.read(cx).game_id.clone();
        cx.spawn(async move |this, cx| {
            let answer = task::attempt(move || engine::compare(&game_id)).await;
            let _ = this.update(cx, |this, cx| {
                this.comparing = false;
                match answer {
                    Ok(perf) => this.perf = Some(perf),
                    Err(error) => Toast::error(&error).key("engine-performance").show(cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn mod_name(&self, path: &str) -> String {
        let Some(name) = self.names.of(path) else { return path.to_owned() };
        [name.item, name.name, name.part].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" / ")
    }

    /// A script by its Mod, or by its file where it is the importer's own.
    fn script_name(&self, path: &str) -> String {
        match self.names.of(path) {
            Some(_) => self.mod_name(path),
            None => path.rsplit(['\\', '/']).next().unwrap_or(path).to_owned(),
        }
    }

    fn costs(&self, perf: &Performance, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if perf.hidden {
            return Vec::new();
        }
        let width = px(300.);
        let mods = perf.packs.iter().map(|load| Cost { name: self.mod_name(&load.path).into(), ms: load.ms });
        let mods = shared::costs("mod-costs", mods, MODS, width)
            .map(|bars| shared::ranked(shared::text("costs"), shared::text("costsHint"), bars).into_any_element());
        let toggle = cx.listener(|part, open: &bool, _, cx| {
            part.more = *open;
            cx.notify();
        });
        let more = Disclosure::new("performance-more", text("performance.more")).open(self.more).on_toggle(toggle);
        let more = if self.more {
            let scripts = perf.scripts.iter().map(|load| Cost { name: self.script_name(&load.path).into(), ms: load.ms });
            let scripts = shared::costs("script-costs", scripts, SCRIPTS, width)
                .map(|bars| shared::ranked(text("performance.scripts"), text("performance.scriptsHint"), bars));
            let stages = STAGES.iter().filter_map(|stage| {
                let load = perf.stages.get(*stage)?;
                Some(Cost { name: text(&format!("performance.stages.{stage}")).into(), ms: load.ms })
            });
            let stages = shared::costs("stage-costs", stages, STAGES.len(), width)
                .map(|bars| shared::ranked(text("performance.work"), text("performance.workHint"), bars));
            more.child(div().py(px(12.)).flex().flex_col().gap(px(20.)).children(scripts).children(stages))
        } else {
            more
        };
        mods.into_iter().chain([more.into_any_element()]).collect()
    }
}

impl Render for PerformancePart {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = cx.tokens().clone();
        let live = self.engine.read(cx).can(COMMAND);
        let group = SettingGroup::new(text("performance.title")).description(text("performance.hint"));
        if !live {
            return groups().child(group.child(div().pt(px(12.)).child(Notice::new(Tone::Neutral, text("performance.notRunning")))));
        }
        let label = text(if self.on { "performance.stop" } else { "performance.start" });
        let look = Button::new("measure", label)
            .small()
            .icon(if self.on { Lucide::Square } else { Lucide::Activity })
            .disabled(self.comparing)
            .on_click(cx.listener(|part, _, _, cx| part.toggle(cx)));
        let compare = Button::new("compare", shared::text("compareAction"))
            .small()
            .loading(self.comparing)
            .on_click(cx.listener(|part, _, _, cx| part.compare(cx)));
        let compare = SettingRow::new("compare-row", shared::text("compareTitle"))
            .description(text("performance.compareHint"))
            .control(compare);
        let results = self.perf.as_ref().and_then(|perf| shared::comparison(&perf.compare, &tokens));
        let group = group.action(look).child(compare).children(results);
        let Some(perf) = self.perf.clone().filter(|_| self.on) else {
            let waits = self.on.then(|| super::super::placeholder_rows(3));
            return groups().gap(px(16.)).child(group).children(waits);
        };
        groups()
            .gap(px(16.))
            .child(group)
            .child(shared::numbers(&perf, text("performance.engine"), &tokens))
            .children(self.costs(&perf, cx))
    }
}
