//! What the screen shows with EFMR, with or without Mods.

mod cloth;
mod outline;
mod profile;
pub mod squad;
mod voices;
mod weather;

use qaqr_core::{
    api::endfield::{EfmrStatus, OptionField, Shortcut},
    view::efmr_keys::value_name,
};
use qaqr_ui::{label::Key, prelude::*};

use self::{cloth::ClothGroup, outline::OutlineGroup, voices::VoicesGroup};
use super::{
    keys_button,
    state::{Efmr, unavailable},
    switch_row,
};
use crate::registry::{Head, SettingsPart, groups};

pub struct ViewPage {
    efmr: Entity<Efmr>,
    outline: Entity<OutlineGroup>,
    cloth: Entity<ClothGroup>,
    voices: Entity<VoicesGroup>,
}

/// The game's own ink versions, which everybody else does not see.
const INK: [OptionField; 3] = [OptionField::InkWeapon, OptionField::InkCharacter, OptionField::InkEffects];

impl ViewPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let efmr = Efmr::of(window, cx);
        Self {
            outline: cx.new(|cx| OutlineGroup::new(efmr.clone(), cx)),
            cloth: cx.new(|cx| ClothGroup::new(efmr.clone(), cx)),
            voices: cx.new(|cx| VoicesGroup::new(efmr.clone(), cx)),
            efmr,
        }
    }
}

fn supported(status: &EfmrStatus) -> bool {
    let fields = [OptionField::RadialBlur, OptionField::Outline, OptionField::SquadSnow];
    status.uid.is_some()
        || status
            .options
            .as_ref()
            .is_some_and(|options| options.read_only || fields.iter().any(|field| options.has(*field)))
}

impl SettingsPart for ViewPage {
    fn head(&mut self, head: Head, _: &mut Window, cx: &mut Context<Self>) -> Head {
        Efmr::head(&self.efmr, head.description(t!("settings.efmr.pages.viewSummary")), cx)
    }

    fn shown(&mut self, shown: bool, _: Option<SharedString>, _: &mut Window, cx: &mut Context<Self>) {
        self.efmr.update(cx, |efmr, cx| efmr.show(shown, cx));
        if shown {
            self.voices.update(cx, |voices, cx| voices.listen(cx));
        }
    }
}

impl Render for ViewPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(instead) = unavailable(&self.efmr, supported, cx) {
            return groups().child(instead);
        }
        let Some(status) = self.efmr.read(cx).read(cx).cloned() else { return groups() };
        let options = status.options.clone().unwrap_or_default();
        let hud = options.shortcut(Shortcut::HudKey).map(|key| {
            SettingRow::new("hud", t!("settings.efmrKeys.actions.hud_key"))
                .description(t!("settings.efmrKeys.hints.hud_key"))
                .control(Key::new(value_name(key)))
                .control(keys_button("framework"))
        });
        let screen = [OptionField::RadialBlur, OptionField::DamageText];
        let screen = screen.into_iter().filter(|field| options.has(*field)).map(|field| switch_row(&self.efmr, field, &options, cx));
        let screen: Vec<_> = screen.collect();
        let ink = options.has(INK[0]).then(|| {
            SettingGroup::new(t!("settings.efmr.options.groups.ink"))
                .description(t!("settings.efmr.options.inkSummary"))
                .children(INK.map(|field| switch_row(&self.efmr, field, &options, cx)))
        });
        let hdr = SettingRow::new("hdr", t!("settings.endfieldHdr.vulkanTitle"))
            .description(t!("settings.endfieldHdr.vulkanDescription"))
            .control(
                Button::new("open-hdr", t!("common.actions.open"))
                    .small()
                    .icon(Lucide::Sun)
                    .on_click(|_, _, cx| session::open(Route::GameSettings(Some("endfield-hdr".into())), cx)),
            );
        groups()
            .when(options.read_only, |page| page.child(Notice::new(Tone::Warning, t!("backend.efmr.optionsProtected"))))
            .when(options.has(OptionField::Outline), |page| page.child(self.outline.clone()))
            .children(weather::weather(&self.efmr, &options, cx))
            .children(ink)
            .when(status.cloth.is_some(), |page| page.child(self.cloth.clone()))
            .when(status.voices.is_some(), |page| page.child(self.voices.clone()))
            .children(profile::profile(&self.efmr, &status, cx))
            .child(SettingGroup::new(t!("desktop.efmr.screen")).children(hud).children(screen).child(hdr))
    }
}
