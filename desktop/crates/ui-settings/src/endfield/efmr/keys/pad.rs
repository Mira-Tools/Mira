//! The gamepad on the keys page: the picture, the chord that switches the camera, and what a button can do.

use std::sync::Arc;

use qaqr_core::{
    api::endfield::{CameraField, CameraPad, KeyRow, KeySubject, PadField},
    view::efmr_keys::{KeyList, VisibleKeys},
};
use qaqr_ui::prelude::*;

use super::{
    KeysPage,
    gamepad::{Gamepad, action_name, chord_picker, pad_menu},
    text,
};

impl KeysPage {
    /// Changes buttons from outside of the page's own listeners.
    fn rebinds(view: WeakEntity<Self>) -> impl Fn(Vec<(PadField, String)>, &mut App) + Clone + 'static {
        move |changes, cx| {
            let _ = view.update(cx, |page, cx| page.rebind(changes, cx));
        }
    }

    fn rebind(&mut self, changes: Vec<(PadField, String)>, cx: &mut Context<Self>) {
        let changes = changes.into_iter().map(|(field, value)| (CameraField::Pad(field), value.as_str().into()));
        let changes: Vec<(CameraField, qaqr_core::api::endfield::CameraValue)> = changes.collect();
        self.efmr.update(cx, |efmr, cx| efmr.change_camera(changes, cx));
    }

    pub(super) fn gamepad(
        &self,
        list: &Arc<KeyList>,
        visible: &VisibleKeys,
        cx: &mut Context<Self>,
    ) -> Option<SettingGroup> {
        if visible.pad.is_empty() {
            return None;
        }
        let rows = &list.keys.rows;
        let find = |wanted: fn(&KeySubject) -> bool| rows.iter().find(|row| wanted(&row.subject));
        let switch = find(|subject| matches!(subject, KeySubject::PadSwitch));
        let on = switch.and_then(|row| row.edit.as_ref()).is_some_and(|edit| edit.value() == "on");
        let locked = list.keys.camera_read_only;
        let saved = list.pad();
        // A runtime with fixed bindings still shows which they are.
        let shown = saved.clone().unwrap_or_else(|| {
            let value = |field: PadField| {
                let row =
                    rows.iter().find(|row| matches!(row.subject, KeySubject::Pad { field: own, .. } if own == field));
                row.and_then(|row| row.key.clone()).unwrap_or_else(|| field.default_value().to_owned())
            };
            CameraPad::new(|field| Some(value(field))).unwrap_or_default()
        });
        let mut picture = Gamepad::new(shown.clone()).chord(on);
        if saved.is_some() && !locked {
            let (view, pad) = (cx.weak_entity(), shown.clone());
            picture = picture.on_pick(move |input, position, window, cx| {
                let (rebind, pad) = (Self::rebinds(view.clone()), pad.clone());
                open_menu_at(position, move |_, _| pad_menu(&pad, input, rebind.clone()), window, cx);
            });
        }
        let mut group = SettingGroup::new(text("sources.cameraPad"));
        if saved.is_some() {
            group = group.description(text("pad.hint"));
        }
        if saved.as_ref().is_some_and(|pad| !pad.is_default()) && !locked {
            group =
                group.action(Button::new("reset-pad", text("pad.reset")).small().ghost().icon(Lucide::Undo2).on_click(
                    cx.listener(|page, _, _, cx| {
                        let all = PadField::ALL.into_iter().map(|field| (field, field.default_value().to_owned()));
                        page.rebind(all.collect(), cx);
                    }),
                ));
        }
        // What the running game does otherwise, once for all buttons that say so.
        let mut attention: Vec<String> = Vec::new();
        let words = |row: &KeyRow| list.describe(row).attention;
        for row in rows.iter().filter(|row| matches!(row.subject, KeySubject::Pad { .. } | KeySubject::PadSwitch)) {
            for line in words(row) {
                let line = format!("{}：{line}", list.title(row));
                if !attention.contains(&line) {
                    attention.push(line);
                }
            }
        }
        let chord = saved.as_ref().map(|pad| chord_picker(pad, locked, Self::rebinds(cx.weak_entity())));
        let switch = switch.map(|row| {
            let mut element = SettingRow::new("pad-switch", list.title(row).into_owned())
                .description(t!("desktop.gamepad.switchHint"));
            if let Some(chord) = chord {
                element = element.control(chord);
            }
            element.control(Switch::new("pad-switch", on).disabled(locked).on_change(cx.listener(
                |page, on: &bool, _, cx| {
                    page.efmr.update(cx, |efmr, cx| efmr.change_camera([(CameraField::PadToggle, *on)], cx));
                },
            )))
        });
        let unbound: Vec<String> =
            PadField::ALL.into_iter().filter(|field| shown.get(*field) == "off").map(action_name).collect();
        Some(
            group
                .child(div().py(px(14.)).child(picture))
                .when(!unbound.is_empty(), |group| {
                    let names = unbound.join(&t!("common.listSeparator"));
                    group.child(Notice::new(Tone::Neutral, t!("desktop.gamepad.unboundActions", names = names)))
                })
                .children(switch)
                .children((!attention.is_empty()).then(|| Notice::new(Tone::Warning, attention.join("\n")))),
        )
    }
}
