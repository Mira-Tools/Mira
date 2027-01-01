//! What narrows and orders the list: the loader, tags, sorting, and how enabling behaves.

use qaqr_core::view::{loaders::{LoaderFilter, off_hint}, mod_list::ModSort, overlap::ExclusiveMode};
use qaqr_ui::prelude::*;
use qaqr_ui_extras::preview3d;

use super::ModsView;
use crate::mods::dialogs;

/// A loader, or all of them, as the bar offers it.
struct Choice {
    id: String,
    label: SharedString,
    hint: String,
    count: usize,
    /// Why a launch does not load it, when it does not.
    off: Option<String>,
}

impl ModsView {
    /// Whose Mods are listed, in the forms from wide to narrow. Nothing in games with one loader.
    pub(super) fn loader_forms(&self, cx: &App) -> Vec<AnyElement> {
        let data = self.mods.read(cx);
        let loaders = data.loaders();
        if loaders.loaders.len() < 2 {
            return Vec::new();
        }
        let (total, per_loader) = data.counts();
        let all = Choice {
            id: String::new(),
            label: t!("mods.loaders.all").into(),
            hint: t!("mods.loaders.allHint"),
            count: total.mod_count,
            off: None,
        };
        let own = loaders.loaders.iter().map(|loader| {
            let counts = LoaderFilter { filter: loader.id.clone(), ..loaders.clone() }.counts(*total, per_loader);
            let (enabled, total) = (counts.enabled_count, counts.mod_count);
            let mut hint = t!("mods.loaders.countHint", loader = loader.label, enabled = enabled, total = total);
            if !loader.enabled {
                hint = format!("{hint}\n{}", off_hint(loader));
            }
            let label = loader.label.clone().into();
            let off = (!loader.enabled).then(|| off_hint(loader));
            Choice { id: loader.id.clone(), label, hint, count: total, off }
        });
        let choices: Vec<_> = std::iter::once(all).chain(own).collect();
        let row = |id: &'static str, counted: bool| {
            let mods = self.mods.clone();
            let row = Segmented::new(id, loaders.filter.clone())
                .on_change(move |id: &String, _, cx| mods.update(cx, |mods, cx| mods.choose_loader(id, cx)));
            choices.iter().fold(row, |row, choice| {
                let row = row.option(choice.id.clone(), choice.label.clone()).hint(choice.hint.clone());
                if counted && choice.count > 0 { row.count(choice.count.to_string()) } else { row }
            })
        };
        let wide = [row("loaders", true).into_any_element(), row("loader-names", false).into_any_element()];
        let current = choices.iter().find(|choice| choice.id == loaders.filter).map(|choice| choice.label.clone());
        let (mods, filter) = (self.mods.clone(), loaders.filter.clone());
        let narrow = Button::new("loader", current.unwrap_or_default())
            .trailing(Lucide::ChevronDown)
            .tooltip(t!("mods.loaders.label"))
            .menu(move |_, _| {
                Menu::new().heading(t!("mods.loaders.label")).items(choices.iter().map(|choice| {
                    let (mods, id) = (mods.clone(), choice.id.clone());
                    let item = MenuItem::choice(choice.label.clone(), choice.id == filter)
                        .trailing(choice.count.to_string())
                        .on_click(move |_, _, cx| mods.update(cx, |mods, cx| mods.choose_loader(&id, cx)));
                    match &choice.off {
                        Some(reason) => item.description(reason.clone()),
                        None => item,
                    }
                }))
            });
        wide.into_iter().chain([narrow.into_any_element()]).collect()
    }

    /// The tags to filter by.
    pub(super) fn tag_panel(&self) -> impl Fn(&mut Window, &mut App) -> AnyElement + 'static {
        let mods = self.mods.clone();
        move |_, cx| {
            let quiet = cx.tokens().fg3;
            let data = mods.read(cx);
            let chosen = data.tag_filter().clone();
            let clear = {
                let mods = mods.clone();
                Button::new("clear", t!("mods.library.clearFilters"))
                    .ghost()
                    .small()
                    .on_click(move |_, _, cx| mods.update(cx, |mods, cx| mods.clear_tags(cx)))
            };
            div()
                .w(px(348.))
                .p(px(14.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(div().text_size(text::SMALL).text_color(quiet).child(t!("mods.library.selectTags")))
                .child(chips().children(data.tags().iter().map(|(key, name)| {
                    let (mods, tag) = (mods.clone(), key.clone());
                    Chip::new(SharedString::from(key.clone()), name.clone())
                        .selected(chosen.contains(key))
                        .on_click(move |_, _, cx| mods.update(cx, |mods, cx| mods.toggle_tag(&tag, cx)))
                })))
                .when(!chosen.is_empty(), |panel| panel.child(div().flex().justify_end().child(clear)))
                .into_any_element()
        }
    }

    pub(super) fn sort_menu(&mut self, cx: &mut Context<Self>) -> Menu {
        let sort = self.mods.read(cx).sort();
        let choice = |by: ModSort, label: String, chosen: bool| {
            MenuItem::choice(label, chosen).on_click(cx.listener(move |this, _, _, cx| {
                this.mods.update(cx, |mods, cx| mods.set_sort(by, cx));
                this.items.scroll_to_top();
            }))
        };
        Menu::new()
            // Sorting by state is sorting by name: every order begins with the enabled Mods.
            .item(choice(ModSort::Name, t!("common.fields.name"), matches!(sort, ModSort::Name | ModSort::Enabled)))
            .item(
                choice(ModSort::Time, t!("mods.library.sortTime"), sort == ModSort::Time)
                    .description(t!("mods.library.sortTimeHint")),
            )
            .item(
                choice(ModSort::Custom, t!("mods.library.sortCustom"), sort == ModSort::Custom)
                    .description(t!("mods.library.sortCustomHint")),
            )
            .separator()
            .item(
                MenuItem::new(t!("mods.library.prioritizeEnabled"))
                    .icon(Lucide::ArrowUpToLine)
                    .description(t!("desktop.mods.prioritizeHint"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.mods.update(cx, |mods, cx| mods.prioritize_enabled(cx));
                        this.items.scroll_to_top();
                    })),
            )
    }

    pub(super) fn more_menu(&mut self, cx: &mut Context<Self>) -> Menu {
        let mods = self.mods.read(cx);
        let (exclusive, collections) = (mods.exclusive(), mods.shows_collections());
        let has_enabled = mods.section_counts().iter().any(|counts| counts.shown.enabled_count > 0);
        let is_empty = mods.cards().is_empty();
        // Covers can be drawn for Mods that can be shown in 3D and have no picture yet.
        let can_draw_covers = mods.mods().iter().any(|item| preview3d::supports(item) && !mods.has_cover(item));
        let mode = |mode: ExclusiveMode, label: &str| {
            MenuItem::choice(t!(label), exclusive == mode).on_click(cx.listener(move |this, _, _, cx| {
                this.mods.update(cx, |mods, cx| mods.set_exclusive(mode, cx));
            }))
        };
        Menu::new()
            .width(px(272.))
            .heading(t!("desktop.mods.whenEnabling"))
            .item(mode(ExclusiveMode::Off, "mods.library.exclusiveOff"))
            .item(mode(ExclusiveMode::Character, "mods.library.exclusiveCharacter"))
            .item(
                mode(ExclusiveMode::Part, "mods.library.exclusivePart")
                    .description(t!("mods.library.exclusivePartHint")),
            )
            .separator()
            .item(MenuItem::check(t!("mods.library.collectionHint"), collections).on_click(cx.listener(
                |this, _, _, cx| {
                    this.mods.update(cx, |mods, cx| mods.set_collections(!mods.shows_collections(), cx));
                },
            )))
            .item(MenuItem::check(t!("desktop.mods.showDetails"), self.details_open).on_click(cx.listener(
                |this, _, _, cx| {
                    this.details_open = !this.details_open;
                    cx.notify();
                },
            )))
            .separator()
            .item(
                MenuItem::new(t!("desktop.mods.chooseSeveral"))
                    .icon(Lucide::ListChecks)
                    .disabled(is_empty)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.mods.update(cx, |mods, cx| mods.start_choosing(cx));
                    })),
            )
            .item(
                MenuItem::new(t!("mods.library.locateEnabled"))
                    .icon(Lucide::LocateFixed)
                    .disabled(!has_enabled)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.details_open = true;
                        this.mods.update(cx, |mods, cx| mods.reveal_next_enabled(cx));
                    })),
            )
            .item(MenuItem::new(t!("mods.sections.createCustom")).icon(Lucide::Shirt).on_click(cx.listener(
                |this, _, window, cx| dialogs::edit_section(&this.mods, None, window, cx),
            )))
            .items(can_draw_covers.then(|| {
                MenuItem::new(t!("mods.efmr3d.covers")).icon(Lucide::Images).on_click(cx.listener(
                    |this, _, window, cx| {
                        let character = this.mods.read(cx).character().clone();
                        preview3d::open_covers(character, window, cx);
                    },
                ))
            }))
    }

    /// The tags the list is filtered by. Each can be lifted here.
    pub(super) fn tag_row(&mut self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let mods = self.mods.read(cx);
        if mods.tag_filter().is_empty() {
            return None;
        }
        let chosen: Vec<_> = mods.tags().iter().filter(|(key, _)| mods.tag_filter().contains(key)).cloned().collect();
        let count = mods.cards().len();
        let quiet = cx.tokens().fg3;
        Some(
            chips()
                .items_center()
                .children(chosen.into_iter().map(|(key, name)| {
                    let tag = key.clone();
                    Chip::new(SharedString::from(key), format!("#{name}")).selected(true).on_remove(cx.listener(
                        move |this, _, _, cx| this.mods.update(cx, |mods, cx| mods.toggle_tag(&tag, cx)),
                    ))
                }))
                .child(div().text_size(text::SMALL).text_color(quiet).child(format!(
                    "{} {count} {}",
                    t!("mods.library.matchedCountPrefix"),
                    t!("mods.library.modCountSuffix")
                ))),
        )
    }
}
