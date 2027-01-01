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
    status.backend == Backend::Dx12 && !status.support.addon_extras
}

impl ViewPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { engine: Engine::of(window, cx), hdr: cx.new(|cx| HdrPart::new(window, cx)) }
    }

    fn interface(rows: &Rows<Engine>, settings: &EngineSettings, status: &EngineStatus) -> SettingGroup {
        let key = settings.key(EngineField::HudKey);
        let hide = SettingRow::new("hide-key", text("view.hud_key"))
            .description(text("view.hud_keyHint"))
            .when_some(key, |row, key| row.control(Key::new(engine::key_label(&key))))
            .control(keys_button());
        SettingGroup::new(text("view.interface"))
            .child(rows.switch(EngineField::HideUid))
            .when(!is_old(status), |group| group.child(hide))
            .when(settings.has(EngineField::HideHud), |group| group.child(rows.switch(EngineField::HideHud)))
    }

    fn characters(rows: &Rows<Engine>, settings: &EngineSettings, status: &EngineStatus) -> SettingGroup {
        let group = SettingGroup::new(text("view.figures")).child(rows.switch(EngineField::HideOutlines));
        if settings.has(EngineField::OutlineWidth) && !is_old(status) {
            return group
                .when(!settings.is_on(EngineField::HideOutlines), |group| {
                    group.child(rows.percent(EngineField::OutlineWidth, [0.25, 3., 0.25]))
                })
                .child(rows.switch(EngineField::RayTracedMods));
        }
        if !settings.has(EngineField::Copies) {
            return group;
        }
        let copies = [("on", "copiesOn"), ("one", "copiesOne"), ("off", "copiesOff")];
        group.child(rows.choice(EngineField::Copies, &copies.map(|(word, name)| (word, text(&format!("view.{name}"))))))
    }

    fn lights(rows: &Rows<Engine>, settings: &EngineSettings) -> SettingGroup {
        let most = settings.number(EngineField::LightBrightness).max(BRIGHTEST);
        SettingGroup::new(text("view.lights"))
            .child(rows.switch(EngineField::CharacterLights))
            .when(settings.is_on(EngineField::CharacterLights), |group| {
                group.child(rows.slider(EngineField::LightBrightness, [0., most, 0.1], text("view.times")))
            })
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
        if let Some(instead) = Engine::instead(&self.engine, cx) {
            return groups().child(instead);
        }
        let Some(Held { status, settings, .. }) = self.engine.read(cx).held(cx).cloned() else { return groups() };
        let rows = Rows::new(&self.engine, &settings, "view");
        // The add-on had these before it had anything to ask.
        let notes = match status.backend {
            Backend::Dx11 => Engine::notes(&self.engine, &[EngineFile::Display], |support| support.display, "", cx),
            Backend::Dx12 => Engine::notes(&self.engine, &[EngineFile::Addon], |_| true, "", cx),
        };
        groups()
            .children(notes)
            .children(is_old(&status).then(|| {
                Notice::new(Tone::Info, text("view.oldAddon")).action(versions_button(text("notes.update")))
            }))
            .child(Self::interface(&rows, &settings, &status))
            .child(Self::characters(&rows, &settings, &status))
            .child(Self::lights(&rows, &settings))
            .child(
                SettingGroup::new(text("view.textures"))
                    .child(rows.switch(EngineField::Mips))
                    .child(rows.switch(EngineField::Look)),
            )
            .child(self.hdr.clone())
    }
}
