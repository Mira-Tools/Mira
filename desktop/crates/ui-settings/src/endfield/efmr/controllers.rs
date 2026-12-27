//! EFMR selects its controller drivers at startup. These options stay in efmr-options.ini.

use qaqr_core::api::endfield::{NativeOptions, OptionField};
use qaqr_ui::prelude::*;

use super::{
    state::{Efmr, unavailable},
    switch_row,
};
use crate::registry::{Head, SettingsPart, groups};

const CONTROLLERS: [OptionField; 2] = [OptionField::DualSenseEdge, OptionField::SteamController];

fn text(key: &str) -> String {
    t!(format!("settings.efmr.options.{key}"))
}

pub struct Controllers {
    efmr: Entity<Efmr>,
}

impl Controllers {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { efmr: Efmr::of(window, cx) }
    }

    fn steam_mode(&self, options: &NativeOptions, cx: &mut Context<Self>) -> Option<SettingRow> {
        if !options.is_on(OptionField::SteamController) {
            return None;
        }
        let field = OptionField::SteamInput;
        let steam = options.get(field)? == "on";
        let modes = Segmented::new(field.name(), steam)
            .option(true, text("steamInput"))
            .option(false, text("direct"))
            .on_change(cx.listener(move |page, steam: &bool, _, cx| {
                let value = if *steam { "on" } else { "off" };
                page.efmr.update(cx, |efmr, cx| efmr.set_option(field, value, cx));
            }));
        let hint = if steam { "hints.steam_input" } else { "hints.direct" };
        Some(SettingRow::new(field.name(), text(field.name())).description(text(hint)).control(modes))
    }
}

impl SettingsPart for Controllers {
    fn head(&mut self, head: Head, _: &mut Window, _: &mut Context<Self>) -> Head {
        head.description(text("controllerSummary"))
    }

    fn shown(&mut self, shown: bool, _: Option<SharedString>, _: &mut Window, cx: &mut Context<Self>) {
        self.efmr.update(cx, |efmr, cx| efmr.show(shown, cx));
    }
}

impl Render for Controllers {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let supported = |opts: &NativeOptions| opts.read_only || CONTROLLERS.iter().any(|field| opts.has(*field));
        if let Some(instead) = unavailable(&self.efmr, |status| status.options.as_ref().is_some_and(supported), cx) {
            return groups().child(instead);
        }
        let options = self.efmr.read(cx).read(cx).and_then(|status| status.options.clone()).unwrap_or_default();
        if options.read_only {
            return groups().child(Notice::new(Tone::Warning, t!("backend.efmr.optionsProtected")));
        }
        let mut group = SettingGroup::new("");
        for field in CONTROLLERS {
            if options.has(field) {
                group = group.child(switch_row(&self.efmr, field, &options, cx));
            }
        }
        groups().child(group.children(self.steam_mode(&options, cx)))
    }
}
