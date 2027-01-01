//! What the screen of the game shows: its interface, names and numbers, how characters are drawn, and the effects.

use qaqr_core::api::spf::{self, SpfField, SpfFile, SpfSettings, SpfValue};
use qaqr_ui::{label::Key, prelude::*};

use super::{
    keys::keys_button,
    state::{Spf, text},
};
use crate::{
    registry::{Head, SettingsPart, groups},
    rows::Rows,
};

/// The three places of the UID. The last two follow the first until they are set.
const PLACES: [SpfField; 3] = [SpfField::HideUid, SpfField::HideUidProfile, SpfField::HideUidPhoto];

pub struct ViewPage {
    spf: Entity<Spf>,
}

impl ViewPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { spf: Spf::of(window, cx) }
    }

    fn interface(rows: &Rows<Spf>, settings: &SpfSettings) -> SettingGroup {
        let key = settings.key(SpfField::HudKey);
        let hide = SettingRow::new("hide-key", text("picture.hide_key"))
            .description(text("picture.hide_keyHint"))
            .when_some(key, |row, key| row.control(Key::new(key.label())))
            .control(keys_button("framework"));
        SettingGroup::new(text("picture.interface"))
            .child(hide)
            .child(rows.switch(SpfField::KeepDialogue))
            .child(rows.switch(SpfField::HideDamage))
    }

    /// Each place has a switch of its own, so the ones that follow the first are written with it.
    fn identity(&self, rows: &Rows<Spf>, settings: &SpfSettings) -> SettingGroup {
        let locked = settings.protected(SpfFile::Main).is_some();
        let states = PLACES.map(|place| settings.is_on(place));
        let uid = PLACES.into_iter().enumerate().map(|(index, place)| {
            let spf = self.spf.downgrade();
            let change = move |on: &bool, _: &mut Window, cx: &mut App| {
                let changes = PLACES.into_iter().zip(states).enumerate().map(|(other, (place, state))| {
                    let on = if other == index { *on } else { state };
                    (place, Some(SpfValue::from(on)))
                });
                let changes = changes.collect();
                let _ = spf.update(cx, |spf, cx| spf.set_all(changes, cx));
            };
            SettingRow::new(place.key(), text(&format!("picture.{}", place.key())))
                .disabled(locked)
                .control(Switch::new(place.key(), states[index]).disabled(locked).on_change(change))
        });
        SettingGroup::new(text("picture.identity"))
            .description(text("picture.identityHint"))
            .children(uid.collect::<Vec<_>>())
            .child(rows.switch(SpfField::HideName))
    }

    fn characters(rows: &Rows<Spf>, settings: &SpfSettings, spf: &Entity<Spf>) -> SettingGroup {
        let locked = settings.protected(SpfFile::View).is_some();
        let best = settings.word(SpfField::Lod0) == "characters";
        let spf = spf.downgrade();
        let lod = SettingRow::new("lod0", text("picture.lod0")).description(text("picture.lod0Hint")).disabled(locked).control(
            Switch::new("lod0", best).disabled(locked).on_change(move |on: &bool, _, cx| {
                let word = if *on { "characters" } else { "off" };
                let _ = spf.update(cx, |spf, cx| spf.set(SpfField::Lod0, word, cx));
            }),
        );
        SettingGroup::new(text("picture.characters"))
            .child(rows.switch(SpfField::KeepClose))
            .child(rows.switch(SpfField::NearClip))
            .child(lod)
    }

    fn effects(rows: &Rows<Spf>) -> SettingGroup {
        let effects =
            [SpfField::MotionBlur, SpfField::Aberration, SpfField::Vignette, SpfField::Grain, SpfField::Bloom];
        SettingGroup::new(text("picture.effects"))
            .children(effects.map(|field| rows.effect(field)))
            .child(rows.own(SpfField::Sharpen, 1., [0., 3., 0.1], ""))
            .child(rows.own(SpfField::ViewDistance, 1.5, [0.5, 4., 0.1], text("picture.times")))
            .child(rows.own(SpfField::FpsLimit, 120., [30., 360., 5.], text("picture.fps")))
    }

    fn hdr(&self, on: Option<bool>) -> SettingGroup {
        let spf = self.spf.downgrade();
        let row = SettingRow::new("auto-hdr", text("picture.auto_hdr"))
            .description(text(if on.is_some() { "picture.auto_hdrHint" } else { "picture.gameMissing" }))
            .disabled(on.is_none());
        SettingGroup::new(text("picture.hdr")).child(row.control(
            Switch::new("auto-hdr", on.unwrap_or_default()).disabled(on.is_none()).on_change(move |on: &bool, _, cx| {
                let on = *on;
                let done = |()| Some(Toast::new(text("saved")).success());
                let _ = spf.update(cx, |spf, cx| spf.run(move || spf::set_auto_hdr(on), done, cx));
            }),
        ))
    }
}

impl SettingsPart for ViewPage {
    fn head(&mut self, head: Head, _: &mut Window, cx: &mut Context<Self>) -> Head {
        Spf::bar(&self.spf, head, "view", cx)
    }

    fn shown(&mut self, shown: bool, _: Option<SharedString>, _: &mut Window, cx: &mut Context<Self>) {
        self.spf.update(cx, |spf, cx| spf.show(shown, cx));
    }
}

impl Render for ViewPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(instead) = Spf::instead(&self.spf, cx) {
            return groups().child(instead);
        }
        let Some(held) = self.spf.read(cx).held(cx).cloned() else { return groups() };
        let rows = Rows::new(&self.spf, &held.settings, "picture");
        groups()
            .children(Spf::notes(&self.spf, &[SpfFile::Main, SpfFile::View], cx))
            .child(Self::interface(&rows, &held.settings))
            .child(self.identity(&rows, &held.settings))
            .child(Self::characters(&rows, &held.settings, &self.spf))
            .child(Self::effects(&rows))
            .child(self.hdr(held.auto_hdr))
    }
}
