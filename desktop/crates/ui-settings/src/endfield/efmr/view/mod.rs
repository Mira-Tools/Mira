//! What the screen shows with EFMR, with or without Mods.

mod cloth;
mod outline;
mod profile;
pub mod squad;
mod weather;

use std::time::{Duration, SystemTime};

use qaqr_core::{
    api::{
        efmr::{self, PhoneLayout, Standing},
        endfield::{EfmrStatus, NativeOptions, OptionField, Shortcut},
    },
    task,
    view::efmr_keys::value_name,
};
use qaqr_ui::{label::Key, prelude::*};

use self::{cloth::ClothGroup, outline::OutlineGroup};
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
    /// What the running game said last about the layout of phones.
    phone: Option<PhoneLayout>,
    /// When the options were written last.
    written: Option<SystemTime>,
    shown: bool,
    looking: bool,
}

/// How often the options are looked at while the page shows.
const LOOK: Duration = Duration::from_secs(3);

/// The game's own ink versions, which everybody else does not see.
const INK: [OptionField; 3] = [OptionField::InkWeapon, OptionField::InkCharacter, OptionField::InkEffects];

impl ViewPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let efmr = Efmr::of(window, cx);
        Self {
            outline: cx.new(|cx| OutlineGroup::new(efmr.clone(), cx)),
            cloth: cx.new(|cx| ClothGroup::new(efmr.clone(), cx)),
            efmr,
            phone: None,
            written: None,
            shown: false,
            looking: false,
        }
    }

    /// Keys in the game write the options as well, which the page follows while it shows.
    fn look(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.looking, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                let uses_phone = this.read_with(cx, |this, cx| {
                    let options = this.efmr.read(cx).read(cx).and_then(|status| status.options.as_ref());
                    options.is_some_and(uses_phone)
                });
                let Ok(uses_phone) = uses_phone else { break };
                let look = move || Ok((efmr::options_written(), uses_phone.then(efmr::phone_layout).flatten()));
                let (written, phone) = task::attempt(look).await.unwrap_or_default();
                let go_on = this.update(cx, |this, cx| {
                    let before = std::mem::replace(&mut this.written, written);
                    if before.is_some() && before != written {
                        this.efmr.update(cx, |efmr, cx| efmr.status.update(cx, |status, cx| status.refresh(cx)));
                    }
                    if this.phone != phone {
                        this.phone = phone;
                        cx.notify();
                    }
                    this.looking = this.shown;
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

    fn phone_layout(&self, options: &NativeOptions, cx: &Context<Self>) -> Option<[SettingRow; 2]> {
        let key = options.shortcut(Shortcut::PhoneLayoutKey)?;
        let missing = match &self.phone {
            Some(PhoneLayout { state: Standing::Unavailable, .. }) => Some(t!("desktop.efmr.characters.unavailable")),
            Some(PhoneLayout { missing: Some(missing), .. }) if !missing.is_empty() => Some(t!("desktop.efmr.characters.phonePartly")),
            _ => None,
        };
        let key = SettingRow::new("phone-key", t!("settings.efmrKeys.actions.phone_layout_key"))
            .control(Key::new(value_name(key)))
            .control(keys_button("framework"));
        let row = switch_row(&self.efmr, OptionField::PhoneLayout, options, cx);
        Some([row.when_some(missing, |row, missing| row.note(Tone::Warning, missing)), key])
    }
}

/// Whether the running game has anything to do with the layout of phones.
fn uses_phone(options: &NativeOptions) -> bool {
    options.is_on(OptionField::PhoneLayout) || options.shortcut(Shortcut::PhoneLayoutKey).is_some_and(|key| key != "off")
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
        self.shown = shown;
        self.efmr.update(cx, |efmr, cx| efmr.show(shown, cx));
        if shown {
            self.look(cx);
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
        let phone = self.phone_layout(&options, cx);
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
            .children(profile::profile(&self.efmr, &status, cx))
            .child(SettingGroup::new(t!("desktop.efmr.screen")).children(hud).children(screen).children(phone.into_iter().flatten()).child(hdr))
    }
}
