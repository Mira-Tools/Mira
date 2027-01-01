//! What the engine changes in the picture: the interface, how characters are drawn and lit, and which textures count as
//! one. On Direct3D 12 the same settings are those of the add-on, which does the rest by itself and can show HDR.

use qaqr_core::api::engine::{self, Backend, EngineField, EngineFile, EngineSettings, EngineStatus};
use qaqr_ui::prelude::*;

use super::{
    hdr::HdrPart,
    state::{Engine, Held, keys_button, text, versions_button},
};
use crate::{
    registry::{Head, SettingsPart, groups},
    rows::Rows,
};

/// The strongest light offered. A file can have more on Direct3D 11.
const BRIGHTEST: f64 = 3.;

pub struct ViewPage {
    engine: Entity<Engine>,
    hdr: Entity<HdrPart>,
}

/// The add-on is from before some of its switches.
fn is_old(status: &EngineStatus) -> bool {
    status.backend == Backend::Dx12 && !status.takes(EngineField::RayTracedMods)
}

/// A part of the page with the settings this build does something for, or nothing without any.
fn part(title: &str, rows: impl IntoIterator<Item = Option<SettingRow>>) -> Option<SettingGroup> {
    let rows: Vec<SettingRow> = rows.into_iter().flatten().collect();
    (!rows.is_empty()).then(|| SettingGroup::new(text(title)).children(rows))
}

impl ViewPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { engine: Engine::of(window, cx), hdr: cx.new(|cx| HdrPart::new(window, cx)) }
    }

    fn interface(rows: &Rows<Engine>, settings: &EngineSettings, status: &EngineStatus) -> Option<SettingGroup> {
        let has = |field| status.takes(field);
        let key = settings.key(EngineField::HudKey);
        let hide = || {
            SettingRow::new("hide-key", text("view.hud_key"))
                .description(text("view.hud_keyHint"))
                .when_some(key.clone(), |row, key| row.control(Key::new(engine::key_label(&key))))
                .control(keys_button())
        };
        part("view.interface", [
            has(EngineField::HideUid).then(|| rows.switch(EngineField::HideUid)),
            has(EngineField::HudKey).then(hide),
            has(EngineField::HideHud).then(|| rows.switch(EngineField::HideHud)),
        ])
    }

    fn characters(rows: &Rows<Engine>, settings: &EngineSettings, status: &EngineStatus) -> Option<SettingGroup> {
        let has = |field| status.takes(field);
        let width = has(EngineField::OutlineWidth) && !settings.is_on(EngineField::HideOutlines);
        let copies = [("on", "copiesOn"), ("one", "copiesOne"), ("off", "copiesOff")];
        let copies = || rows.choice(EngineField::Copies, &copies.map(|(word, name)| (word, text(&format!("view.{name}")))));
        part("view.figures", [
            has(EngineField::HideOutlines).then(|| rows.switch(EngineField::HideOutlines)),
            width.then(|| rows.percent(EngineField::OutlineWidth, [0.25, 3., 0.05])),
            has(EngineField::RayTracedMods).then(|| rows.switch(EngineField::RayTracedMods)),
            has(EngineField::Copies).then(copies),
        ])
    }

    fn lights(rows: &Rows<Engine>, settings: &EngineSettings, status: &EngineStatus) -> Option<SettingGroup> {
        let has = |field| status.takes(field);
        let most = settings.number(EngineField::LightBrightness).max(BRIGHTEST);
        let shines = has(EngineField::LightBrightness) && settings.is_on(EngineField::CharacterLights);
        part("view.lights", [
            has(EngineField::CharacterLights).then(|| rows.switch(EngineField::CharacterLights)),
            shines.then(|| rows.slider(EngineField::LightBrightness, [0., most, 0.1], text("view.times"))),
        ])
    }
}

impl SettingsPart for ViewPage {
    fn head(&mut self, head: Head, _: &mut Window, cx: &mut Context<Self>) -> Head {
        Engine::bar(&self.engine, head, "view", cx)
    }

    fn shown(&mut self, shown: bool, _: Option<SharedString>, _: &mut Window, cx: &mut Context<Self>) {
        self.engine.update(cx, |engine, cx| engine.show(shown, cx));
        self.hdr.update(cx, |hdr, cx| hdr.show(shown, cx));
    }
}

impl Render for ViewPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has = |status: &EngineStatus| status.takes(EngineField::HideUid);
        if let Some(instead) = Engine::instead(&self.engine, has, "", cx) {
            return groups().child(instead);
        }
        let Some(Held { status, settings, .. }) = self.engine.read(cx).held(cx).cloned() else { return groups() };
        let rows = Rows::new(&self.engine, &settings, "view");
        // The levels of textures are a matter of their memory to the engine.
        let files: &[EngineFile] = match status.backend {
            Backend::Dx11 => &[EngineFile::Display, EngineFile::Video],
            Backend::Dx12 => &[EngineFile::Addon],
        };
        groups()
            .children(Engine::notes(&self.engine, files, "", cx))
            .children(is_old(&status).then(|| {
                Notice::new(Tone::Info, text("view.oldAddon")).action(versions_button(text("notes.update")))
            }))
            .children(Self::interface(&rows, &settings, &status))
            .children(Self::characters(&rows, &settings, &status))
            .children(Self::lights(&rows, &settings, &status))
            .children(part(
                "view.textures",
                [EngineField::Mips, EngineField::Look, EngineField::AllMips]
                    .map(|field| status.takes(field).then(|| rows.switch(field))),
            ))
            .child(self.hdr.clone())
    }
}
