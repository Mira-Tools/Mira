//! What is set by character: how they speak.

mod voices;

use qaqr_ui::prelude::*;

use self::voices::VoicesGroup;
use super::state::{Efmr, unavailable};
use crate::registry::{Head, SettingsPart, groups};

pub struct CharactersPage {
    efmr: Entity<Efmr>,
    voices: Entity<VoicesGroup>,
}

impl CharactersPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let efmr = Efmr::of(window, cx);
        Self { voices: cx.new(|cx| VoicesGroup::new(efmr.clone(), cx)), efmr }
    }
}

impl SettingsPart for CharactersPage {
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

impl Render for CharactersPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match unavailable(&self.efmr, |status| status.voices.is_some(), cx) {
            Some(instead) => groups().child(instead),
            None => groups().child(self.voices.clone()),
        }
    }
}
