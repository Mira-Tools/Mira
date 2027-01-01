//! Versions with the same content: one of each group is kept, the others go to the recycle bin.

use std::rc::Rc;

use qaqr_core::{
    api::{
        arknights::ModName,
        arknights_storage::{self as api, Amount, Same},
    },
    games::arknights::layout::{part_label, version_label},
    task,
    view::dates,
};
use qaqr_ui::prelude::*;

use super::{StoragePage, bytes, say};
use crate::library::ArknightsLibrary;

const ROW: Pixels = px(44.);
const HEADING: Pixels = px(36.);

struct Duplicates {
    groups: Rc<Vec<Same>>,
    /// Which one of each group stays. Without one all of them do.
    kept: Vec<Option<usize>>,
    /// Group and version of each row.
    rows: Vec<(usize, usize)>,
    list: VirtualState,
    is_removing: bool,
}

/// Opens the groups. `page` looks again when something was removed.
pub fn open(groups: Rc<Vec<Same>>, page: Entity<StoragePage>, window: &mut Window, cx: &mut App) {
    let rows = groups.iter().enumerate().flat_map(|(group, same)| (0..same.copies.len()).map(move |at| (group, at)));
    let (rows, kept) = (rows.collect(), vec![Some(0); groups.len()]);
    let view = cx.new(|cx| Duplicates { groups, kept, rows, list: VirtualState::new(cx), is_removing: false });
    let (state, buttons) = (view.clone(), view.clone());
    Sheet::new(say("duplicates.title"))
        .subtitle(say("duplicates.subtitle"))
        .width(px(560.))
        .fill()
        .body(view)
        .before_close(move |_, cx| !state.read(cx).is_removing)
        .buttons(move |_, cx| {
            let (this, page) = (buttons.clone(), page.clone());
            let own = this.read(cx);
            let spare = own.spare();
            let size = bytes(spare.bytes);
            vec![
                DialogButton::cancel().disabled(own.is_removing),
                DialogButton::new(t!("desktop.ark.storage.duplicates.remove", count = spare.count, size = size))
                    .danger()
                    .busy(own.is_removing)
                    .disabled(spare.count == 0)
                    .keep_open()
                    .on_click(move |window, cx| {
                        let (chosen, page) = (this.clone(), page.clone());
                        Question::new(t!("desktop.ark.storage.duplicates.removeTitle", count = spare.count))
                            .detail(t!("mods.delete.recycleHint"))
                            .danger()
                            .action(t!("common.actions.recycle"))
                            .then(window, cx, move |window, cx| {
                                chosen.update(cx, |this, cx| this.remove(page, window, cx));
                            });
                    }),
            ]
        })
        .open(window, cx);
}

impl Duplicates {
    /// What goes as it is chosen now.
    fn leaving(&self) -> impl Iterator<Item = &api::Copy> {
        self.groups.iter().zip(&self.kept).flat_map(|(group, kept)| {
            let copies = group.copies.iter().enumerate();
            copies.filter(|(at, _)| kept.is_some_and(|kept| kept != *at)).map(|(_, copy)| copy)
        })
    }

    fn spare(&self) -> Amount {
        Amount::of(self.leaving().map(|copy| copy.bytes))
    }

    fn remove(&mut self, page: Entity<StoragePage>, window: &mut Window, cx: &mut Context<Self>) {
        let names: Vec<ModName> = self.leaving().map(|copy| copy.name.clone()).collect();
        self.is_removing = true;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let removed = task::attempt(move || api::arknights_storage_remove(&names)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.is_removing = false;
                cx.notify();
                match removed {
                    Ok(removed) => {
                        super::say_removed(&removed, window, cx);
                        close_layer(window, cx);
                    }
                    Err(error) => Toast::error(&error).show_in(window, cx),
                }
                ArknightsLibrary::global(cx).update(cx, |library, cx| library.read_again(None, cx));
                page.update(cx, |page, cx| page.read(cx));
            });
        })
        .detach();
    }

    fn heading(&mut self, group: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let tokens = cx.tokens().clone();
        let Some(same) = self.groups.get(group) else { return div().into_any_element() };
        let name = &same.copies[0].name;
        let title = SharedString::from(format!("{} · {}", name.character_name, part_label(&name.mod_name)));
        let is_kept = self.kept[group].is_none();
        div()
            .size_full()
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(title))
            .child(
                Checkbox::new(("keep all", group), is_kept).label(say("duplicates.skip")).on_change(cx.listener(
                    move |this, kept: &bool, _, cx| {
                        this.kept[group] = (!kept).then_some(0);
                        cx.notify();
                    },
                )),
            )
            .text_color(tokens.fg)
            .into_any_element()
    }

    fn row(&mut self, row: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let tokens = cx.tokens().clone();
        let Some((group, at)) = self.rows.get(row).copied() else { return div().into_any_element() };
        let copy = &self.groups[group].copies[at];
        let (chosen, stays) = (self.kept[group] == Some(at), self.kept[group].is_none_or(|kept| kept == at));
        let note = match copy.used {
            _ if copy.enabled => say("duplicates.inUse"),
            Some(time) => {
                let date = dates::from_millis(time);
                t!("desktop.ark.storage.duplicates.used", date = date.split(' ').next().unwrap_or_default())
            }
            None => say("duplicates.unused"),
        };
        let mark = if chosen { Lucide::CircleCheck } else { Lucide::Circle };
        div()
            .id("copy")
            .size_full()
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(11.))
            .cursor_pointer()
            .hover(|style| style.bg(tokens.hover))
            .child(icon(mark, px(16.), if chosen { tokens.accent_text } else { tokens.fg3 }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(if stays { tokens.fg } else { tokens.fg3 })
                    .child(version_label(&copy.name.mod_name).to_owned()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(text::SMALL)
                    .text_color(if copy.enabled { tokens.success } else { tokens.fg3 })
                    .child(note),
            )
            .child(
                div()
                    .w(px(72.))
                    .flex()
                    .flex_none()
                    .justify_end()
                    .text_size(text::SMALL)
                    .text_color(tokens.fg2)
                    .child(bytes(copy.bytes)),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.kept[group] = Some(at);
                cx.notify();
            }))
            .into_any_element()
    }
}

impl Render for Duplicates {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let counts = self.groups.iter().map(|group| group.copies.len()).collect();
        div().size_full().child(
            VirtualList::new("duplicates", &self.list, self.rows.len(), cx.processor(Self::row))
                .item_height(ROW)
                .padding(px(12.))
                .sections(counts, HEADING, cx.processor(Self::heading))
                .on_toggle(cx.listener(|this, row: &usize, _, cx| {
                    if let Some((group, at)) = this.rows.get(*row).copied() {
                        this.kept[group] = Some(at);
                        cx.notify();
                    }
                })),
        )
    }
}
