//! The slots of a model, for authors: what each is called, whether it shows something now, and a
//! switch to leave it out.

use std::rc::Rc;

use qaqr_core::games::arknights::view::spine::SlotInfo;
use qaqr_ui::prelude::*;

use super::Previewer;

const ROW: Pixels = px(28.);
const HEAD: Pixels = px(38.);
const WIDTH: Pixels = px(260.);

impl Previewer {
    fn show_all_slots(&mut self, cx: &mut Context<Self>) {
        if let Some(model) = self.model_mut() {
            let count = model.player().slots().count();
            let mut player = model.player_mut();
            (0..count).for_each(|at| player.hide_slot(at, false));
        }
        cx.notify();
    }

    fn slot_row(at: usize, slot: &SlotInfo, cx: &mut Context<Self>) -> AnyElement {
        let tokens = cx.tokens().clone();
        let is_hidden = slot.is_hidden;
        let (symbol, label) = if is_hidden {
            (Lucide::EyeOff, t!("desktop.arkPreview.showSlot"))
        } else {
            (Lucide::Eye, t!("desktop.arkPreview.hideSlot"))
        };
        let eye = IconButton::new("eye", symbol, label).size(px(22.)).on_click(cx.listener(move |this, _, _, cx| {
            if let Some(model) = this.model_mut() {
                model.player_mut().hide_slot(at, !is_hidden);
            }
            cx.notify();
        }));
        div()
            .id(("slot", at))
            .h(ROW)
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(text::SMALL)
            .text_color(if slot.is_shown && !is_hidden { tokens.fg } else { tokens.fg3 })
            .hover(|row| row.bg(tokens.hover))
            .child(div().flex_1().min_w_0().truncate().child(SharedString::from(slot.name.clone())))
            .child(eye)
            .into_any_element()
    }

    /// The list over the picture, when the user asked for it.
    pub(super) fn slots(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.inspecting {
            return None;
        }
        let tokens = cx.tokens().clone();
        let slots: Rc<Vec<SlotInfo>> = Rc::new(self.model()?.player().slots().collect());
        let state = window.use_keyed_state("slots", cx, |_, cx| VirtualState::new(cx)).read(cx).clone();
        let hidden = slots.iter().filter(|slot| slot.is_hidden).count();
        let count = slots.len();
        let rows = cx.processor(move |_: &mut Self, at: usize, _: &mut Window, cx: &mut Context<Self>| {
            slots.get(at).map_or_else(|| div().into_any_element(), |slot| Self::slot_row(at, slot, cx))
        });
        let close = IconButton::new("put away", Lucide::X, t!("common.actions.close")).small().on_click(cx.listener(
            |this, _, _, cx| {
                this.inspecting = false;
                cx.notify();
            },
        ));
        let head = div()
            .pl(px(12.))
            .pr(px(6.))
            .h(HEAD)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child(t!("desktop.arkPreview.slotCount", count = count)))
            .when(hidden > 0, |head| {
                let all = Button::new("show all", t!("desktop.arkPreview.showAll")).small().ghost();
                head.child(all.on_click(cx.listener(|this, _, _, cx| this.show_all_slots(cx))))
            })
            .child(close);
        let list = VirtualList::new("slot list", &state, count, rows).item_height(ROW);
        let panel = div()
            .h(HEAD + ROW * count as f32 + px(20.))
            .max_h_full()
            .occlude()
            .flex()
            .flex_col()
            .glass(&tokens, radius::CONTROL)
            .child(head)
            .child(div().flex_1().min_h_0().child(list));
        let place = div().absolute().top(px(8.)).right(px(8.)).bottom(px(46.)).w(WIDTH).max_w(relative(0.8));
        Some(place.child(panel).into_any_element())
    }
}
