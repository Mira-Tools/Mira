//! Where the stage and each dancer stand, for the page of performances.

use std::sync::Arc;

use qaqr_core::api::efmr::{self, Heard, Motion, Phase};
use qaqr_ui::{
    placing::{PlaceCommands, PlaceEvent, PlacePanel, Standing},
    prelude::*,
};

use super::{motion::MotionPage, said, text};
use crate::say;

/// Those who dance, by what the game's files call them.
fn dancers(motion: &Motion) -> Vec<(u32, String)> {
    let name = |dancer: &efmr::Dancer| {
        let who = t!("desktop.efmr.motion.place.dancer", number = dancer.number);
        let Some(known) = efmr::character_name(&dancer.name) else { return who };
        let stand_in = dancer.stand_in.then(|| text("motion.place.standIn"));
        [who, known.to_owned()].into_iter().chain(stand_in).collect::<Vec<_>>().join(" · ")
    };
    motion.cast.iter().map(|dancer| (dancer.number, name(dancer))).collect()
}

impl MotionPage {
    pub(super) fn panel(window: &mut Window, cx: &mut Context<Self>) -> Entity<PlacePanel> {
        let commands = PlaceCommands {
            put: Arc::new(|dancer, spot| Ok(efmr::place(dancer, spot)?.places.unwrap_or_default())),
            reset: Arc::new(|dancers| Ok(efmr::reset_places(dancers)?.places.unwrap_or_default())),
        };
        let panel = cx.new(|_| PlacePanel::new(commands));
        cx.subscribe_in(&panel, window, |page, _, event: &PlaceEvent, window, cx| {
            // An answer from before it does not turn it back.
            page.revision += 1;
            match event {
                PlaceEvent::Placed(places) => {
                    if let Some(Heard::Said(motion)) = &mut page.motion {
                        motion.places = Some(places.clone());
                    }
                }
                PlaceEvent::Failed(error) => say::failed(error, window, cx),
            }
        })
        .detach();
        panel
    }

    /// Nothing for an EFMR that puts nobody anywhere, and before anything plays: one can only guess then where somebody
    /// is going to stand.
    fn standing(&self) -> Option<Standing> {
        let motion = said(&self.motion).filter(|motion| matches!(motion.phase, Phase::Playing | Phase::Paused))?;
        Some(Standing { dancers: dancers(motion), places: motion.places.clone()?, live: true })
    }

    /// Hands on what the game said last.
    pub(super) fn tell_stage(&self, cx: &mut Context<Self>) {
        if let Some(standing) = self.standing() {
            self.stage.update(cx, |panel, cx| panel.show(standing, cx));
        }
    }

    pub(super) fn stage(&self) -> Option<Entity<PlacePanel>> {
        self.standing().map(|_| self.stage.clone())
    }
}
