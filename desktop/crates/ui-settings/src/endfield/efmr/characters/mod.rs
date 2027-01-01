//! What is set by character: how they speak, who stands at the login, and who keeps dashing.

mod dash;
mod login;
mod packs;
mod voices;

use std::time::Duration;

use qaqr_core::{
    api::efmr::{self, Dash, Heard, Play, Standing, Voices},
    task,
};
use qaqr_ui::prelude::*;

use self::voices::VoicesGroup;
use super::state::{Efmr, unavailable};
use crate::registry::{Head, SettingsPart, groups};

/// How often a running game is asked while the page shows.
const LOOK: Duration = Duration::from_secs(4);

pub struct CharactersPage {
    efmr: Entity<Efmr>,
    voices: Entity<VoicesGroup>,
    /// What the running game said last.
    play: Option<Play>,
    /// Who can keep dashing, which stays known after the game has ended.
    dash: Option<Dash>,
    shown: bool,
    looking: bool,
}

impl CharactersPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let efmr = Efmr::of(window, cx);
        let voices = cx.new(|cx| VoicesGroup::new(efmr.clone(), cx));
        Self { efmr, voices, play: None, dash: None, shown: false, looking: false }
    }

    /// Follows the running game while the page shows.
    fn look(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.looking, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                let heard = task::attempt(|| Ok(efmr::play_state())).await.unwrap_or(Heard::Absent);
                let go_on = this.update(cx, |this, cx| {
                    this.receive(heard, cx);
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

    fn receive(&mut self, heard: Heard<Play>, cx: &mut Context<Self>) {
        let play = match heard {
            // It is asked again soon.
            Heard::Busy => return,
            Heard::Said(play) => Some(play),
            Heard::Absent | Heard::Old | Heard::Silent(_) => None,
        };
        if self.play == play {
            return;
        }
        if let Some(dash) = play.as_ref().and_then(|play| play.dash.clone()).filter(|dash| !dash.characters.is_empty()) {
            self.dash = Some(dash);
        }
        let voices = play.as_ref().and_then(|play| play.voices.as_ref());
        let lacks = |state: fn(&Voices) -> Standing| voices.is_some_and(|voices| state(voices) == Standing::Unavailable);
        let lacking = (lacks(|voices| voices.state), lacks(|voices| voices.short_lines));
        self.voices.update(cx, |voices, cx| voices.tell(lacking, cx));
        self.play = play;
        cx.notify();
    }
}

impl SettingsPart for CharactersPage {
    fn head(&mut self, head: Head, _: &mut Window, cx: &mut Context<Self>) -> Head {
        Efmr::head(&self.efmr, head.description(t!("settings.efmr.pages.viewSummary")), cx)
    }

    fn shown(&mut self, shown: bool, _: Option<SharedString>, _: &mut Window, cx: &mut Context<Self>) {
        self.shown = shown;
        self.efmr.update(cx, |efmr, cx| efmr.show(shown, cx));
        if shown {
            self.voices.update(cx, |voices, cx| voices.listen(cx));
            self.look(cx);
        }
    }
}

impl Render for CharactersPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(instead) = unavailable(&self.efmr, |status| status.voices.is_some(), cx) {
            return groups().child(instead);
        }
        let Some(status) = self.efmr.read(cx).read(cx).cloned() else { return groups() };
        let play = self.play.clone().unwrap_or_default();
        let packs = status.voices.as_ref().and_then(|voices| packs::packs(&self.efmr, voices, play.voices.as_ref(), cx));
        let login = status.login.as_ref().map(|settings| login::login(&self.efmr, settings, play.login.as_ref(), cx));
        let dash = status.dash.as_ref().map(|settings| dash::dash(&self.efmr, settings, play.dash.as_ref(), self.dash.as_ref(), cx));
        groups().child(self.voices.clone()).children(packs).children(login).children(dash)
    }
}
