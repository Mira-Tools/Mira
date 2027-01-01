//! What Mods may take of the graphics card, their sounds and videos, and what they cost. On Direct3D 12 the memory is the
//! business of the add-on, which has other plans for it.

use qaqr_core::api::engine::{Backend, EngineField, EngineFile, EngineSettings, EngineStatus};
use qaqr_ui::prelude::*;

use super::{
    performance::PerformancePart,
    state::{Engine, Held, text},
};
use crate::{
    registry::{Head, SettingsPart, groups},
    rows::Rows,
};

/// In megabytes: what is offered when a limit is first set, and how far it goes.
const CARD: f64 = 8192.;
const CARDS: [f64; 3] = [1024., 32_768., 512.];

pub struct ResourcesPage {
    engine: Entity<Engine>,
    performance: Entity<PerformancePart>,
}

impl ResourcesPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let engine = Engine::of(window, cx);
        Self { performance: cx.new(|cx| PerformancePart::new(engine.clone(), cx)), engine }
    }

    /// The words of a setting with their names.
    fn names(field: EngineField, backend: Backend, name: impl Fn(&str) -> String) -> Vec<(&'static str, String)> {
        field.words(backend).into_iter().map(|word| (word, name(word))).collect()
    }

    fn memory(rows: &Rows<Engine>, settings: &EngineSettings, status: &EngineStatus) -> SettingGroup {
        let sizes = Self::names(EngineField::TextureSize, settings.backend, |word| match word {
            "off" => text("resources.unlimited"),
            size => size.to_owned(),
        });
        let share = || rows.slider(EngineField::GameShare, [10., 80., 5.], "%");
        let group = SettingGroup::new(text("resources.memory"));
        let group = match settings.backend {
            Backend::Dx11 => group
                .child(rows.switch(EngineField::Budget))
                .when(settings.is_on(EngineField::Budget), |group| {
                    group.child(share()).child(rows.limit(EngineField::CardLimit, CARD, CARDS, "MB"))
                }),
            Backend::Dx12 => {
                let plans = Self::names(EngineField::BudgetPlan, settings.backend, |word| match word {
                    "balanced" | "mods" | "original" => text(&format!("resources.plans.{word}")),
                    size => t!("desktop.engine.resources.plans.size", size = size),
                });
                // The add-on got these one after the other.
                let has = |field| status.takes(field);
                let plan = settings.word(EngineField::BudgetPlan);
                group
                    .when(has(EngineField::BudgetPlan), |group| group.child(rows.select(EngineField::BudgetPlan, &plans)))
                    .when(has(EngineField::GameShare) && plan == "balanced", |group| group.child(share()))
                    .when(has(EngineField::FollowDistance) && plan != "original", |group| {
                        group.child(rows.switch(EngineField::FollowDistance))
                    })
                    .when(has(EngineField::ShareTextures), |group| group.child(rows.switch(EngineField::ShareTextures)))
            }
        };
        group
            .when(status.takes(EngineField::TextureSize), |group| group.child(rows.choice(EngineField::TextureSize, &sizes)))
            .child(rows.switch(EngineField::LoadBehind))
    }

    fn media(rows: &Rows<Engine>, settings: &EngineSettings) -> SettingGroup {
        SettingGroup::new(text("resources.media"))
            .child(rows.switch(EngineField::Sounds))
            .when(settings.is_on(EngineField::Sounds), |group| {
                group
                    .child(rows.percent(EngineField::SoundVolume, [0., 2., 0.05]))
                    .child(rows.switch(EngineField::MuteBehind))
            })
            .child(rows.switch(EngineField::Videos))
    }
}

impl SettingsPart for ResourcesPage {
    fn head(&mut self, head: Head, _: &mut Window, cx: &mut Context<Self>) -> Head {
        Engine::bar(&self.engine, head, "resources", cx)
    }

    fn shown(&mut self, shown: bool, _: Option<SharedString>, _: &mut Window, cx: &mut Context<Self>) {
        self.engine.update(cx, |engine, cx| engine.show(shown, cx));
        self.performance.update(cx, |part, cx| part.show(shown, cx));
    }
}

impl Render for ResourcesPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has = |status: &EngineStatus| status.takes(EngineField::LoadBehind) || status.takes(EngineField::Sounds);
        if let Some(instead) = Engine::instead(&self.engine, has, "", cx) {
            return groups().child(instead);
        }
        let Some(Held { status, settings, .. }) = self.engine.read(cx).held(cx).cloned() else { return groups() };
        let rows = Rows::new(&self.engine, &settings, "resources");
        let measures = PerformancePart::is_offered(&status, self.engine.read(cx));
        let file = if status.backend == Backend::Dx12 { EngineFile::Addon } else { EngineFile::Video };
        groups()
            .children(Engine::notes(&self.engine, &[file, EngineFile::Media], "", cx))
            .when(status.takes(EngineField::LoadBehind), |page| page.child(Self::memory(&rows, &settings, &status)))
            .when(status.takes(EngineField::Sounds), |page| page.child(Self::media(&rows, &settings)))
            .when(measures, |page| page.child(self.performance.clone()))
    }
}
