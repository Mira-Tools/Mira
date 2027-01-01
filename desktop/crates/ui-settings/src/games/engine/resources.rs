//! What Mods may take of the graphics card, and their sounds and videos. On Direct3D 12 the memory is the business of the
//! add-on, which has other plans for it.

use qaqr_core::api::engine::{Backend, EngineField, EngineFile, EngineSettings, EngineStatus};
use qaqr_ui::prelude::*;

use super::state::{Engine, Held, text};
use crate::{
    registry::{Head, SettingsPart, groups},
    rows::Rows,
};

/// In megabytes: what is offered when a limit is first set, and how far it goes.
const CARD: f64 = 8192.;
const CARDS: [f64; 3] = [1024., 32_768., 512.];

pub struct ResourcesPage {
    engine: Entity<Engine>,
}

impl ResourcesPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { engine: Engine::of(window, cx) }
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
                let plan = settings.word(EngineField::BudgetPlan);
                group
                    .child(rows.select(EngineField::BudgetPlan, &plans))
                    .when(plan == "balanced", |group| group.child(share()))
                    .when(plan != "original", |group| group.child(rows.switch(EngineField::FollowDistance)))
            }
        };
        // The limit came to the add-on later than the rest.
        let limits = settings.backend == Backend::Dx11 || status.support.addon_extras;
        group
            .when(limits, |group| group.child(rows.choice(EngineField::TextureSize, &sizes)))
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
    }
}

impl Render for ResourcesPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(instead) = Engine::instead(&self.engine, cx) {
            return groups().child(instead);
        }
        let Some(Held { status, settings, .. }) = self.engine.read(cx).held(cx).cloned() else { return groups() };
        let rows = Rows::new(&self.engine, &settings, "resources");
        let (files, has): (_, fn(_) -> bool) = match status.backend {
            Backend::Dx11 => ([EngineFile::Video, EngineFile::Media], |support: qaqr_core::api::engine::Support| support.memory),
            Backend::Dx12 => ([EngineFile::Addon, EngineFile::Media], |_| true),
        };
        let media = status.backend == Backend::Dx11 || status.support.media;
        groups()
            .children(Engine::notes(&self.engine, &files, has, "", cx))
            .child(Self::memory(&rows, &settings, &status))
            .when(media, |page| page.child(Self::media(&rows, &settings)))
    }
}
