//! The keys of performances: what plays, and where the dancers stand.

use std::sync::Arc;

use qaqr_core::{
    api::{efmr::MotionField, endfield::KeySubject},
    view::efmr_keys::{KeyList, key_name},
};
use qaqr_ui::prelude::*;

use super::KeysPage;

/// Buttons of the mouse a dancer can be pulled with. The game has the others.
const BUTTONS: [&str; 3] = ["xbutton1", "xbutton2", "mbutton"];

fn text(key: &str) -> String {
    t!(format!("desktop.efmr.motion.keys.{key}"))
}

fn field(list: &KeyList, row: usize) -> Option<MotionField> {
    match list.keys.rows[row].subject {
        KeySubject::Motion(field) => Some(field),
        _ => None,
    }
}

impl KeysPage {
    pub(super) fn motion(&self, rows: &[usize], list: &Arc<KeyList>, cx: &mut Context<Self>) -> Vec<SettingGroup> {
        let (play, stage): (Vec<usize>, Vec<usize>) =
            rows.iter().partition(|row| field(list, **row).is_some_and(|field| MotionField::PLAY_KEYS.contains(&field)));
        let play = self.section("sources.motion", None, &play, list, cx);
        if stage.is_empty() {
            return play.into_iter().collect();
        }
        let status = self.efmr.read(cx).read(cx);
        let motion = status.and_then(|status| status.motion.clone()).unwrap_or_default();
        let is_free = |(field, key): &(MotionField, &str)| motion.word(*field) != *key;
        let efmr = self.efmr.downgrade();
        let pad = MotionField::PLACE_KEYS.iter().any(is_free).then(|| {
            Button::new("numeric-pad", text("numericPad")).small().icon(Lucide::Keyboard).tooltip(text("numericPadHint")).on_click(
                move |_, _, cx| {
                    let keys = MotionField::PLACE_KEYS.map(|(field, key)| (field, Some(key.into())));
                    let _ = efmr.update(cx, |efmr, cx| efmr.set_motions(keys, cx));
                },
            )
        });
        let mut group = SettingGroup::new(text("stage")).description(text("stageHint"));
        if let Some(pad) = pad {
            group = group.action(pad);
        }
        let rows: Vec<_> = stage
            .iter()
            .map(|index| {
                let row = self.row(list, *index, cx);
                match field(list, *index) {
                    Some(MotionField::DragKey) => row.control(self.mouse_button()),
                    _ => row,
                }
            })
            .collect();
        play.into_iter().chain([group.children(rows)]).collect()
    }

    /// The recorder takes keys alone.
    fn mouse_button(&self) -> IconButton {
        let efmr = self.efmr.downgrade();
        IconButton::new("drag-button", Lucide::Mouse, text("mouse")).menu(move |_, _| {
            Menu::new().items(BUTTONS.map(|button| {
                let efmr = efmr.clone();
                MenuItem::new(key_name(button)).on_click(move |_, _, cx| {
                    let _ = efmr.update(cx, |efmr, cx| efmr.set_motion(MotionField::DragKey, Some(button.into()), cx));
                })
            }))
        })
    }
}
