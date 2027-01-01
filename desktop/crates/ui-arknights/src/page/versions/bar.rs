//! Above the list: its search and filter, and what can be done with the chosen versions.

use qaqr_core::{
    api::{
        arknights::ModName,
        arknights_library::{Edit, arknights_edit_versions, arknights_pin_versions},
    },
    games::arknights::view::versions::{Order, State},
};
use qaqr_ui::prelude::*;

use super::Versions;
use crate::{
    actions::{VersionRef, quietly},
    export,
};

/// Tags offered in a menu, the most used first.
const TAGS: usize = 24;

fn say(name: &str) -> String {
    t!(&format!("desktop.ark.versions.{name}"))
}

fn order_name(order: Order) -> String {
    match order {
        Order::Added => say("byAdded"),
        Order::Used => say("byUsed"),
        Order::Name => t!("common.fields.name"),
        Order::Size => say("size"),
    }
}

const STATES: [(Option<State>, &str); 6] = [
    (None, "all"),
    (Some(State::InUse), "inUse"),
    (Some(State::NotInUse), "notInUse"),
    (Some(State::Never), "never"),
    (Some(State::Idle), "idle"),
    (Some(State::Problem), "problems"),
];

fn state_name(state: Option<State>) -> String {
    STATES.iter().find(|(known, _)| *known == state).map(|(_, name)| say(name)).unwrap_or_default()
}

impl Versions {
    /// What the library's bar shows while versions are listed.
    pub fn search_field(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        SearchField::new("search versions", self.text.clone())
            .placeholder(say("search"))
            .on_change(cx.listener(|this, text: &SharedString, _, cx| this.search(text.clone(), cx)))
    }

    pub fn is_filtered(&self) -> bool {
        self.filter.state.is_some() || self.filter.tag.is_some()
    }

    /// What the button of the filter says: what is set apart from the usual.
    pub fn summary(&self) -> String {
        let state = self.filter.state.map(|state| state_name(Some(state)));
        let tag = self.filter.tag.as_ref().map(|tag| format!("#{tag}"));
        let set: Vec<_> = [state, tag].into_iter().flatten().collect();
        if set.is_empty() { t!("desktop.arknights.filter") } else { set.join(" · ") }
    }

    pub fn filter_menu(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Menu {
        let mut menu = Menu::new().heading(t!("common.fields.display"));
        for (state, name) in STATES {
            menu = menu.item(
                MenuItem::choice(say(name), self.filter.state == state)
                    .on_click(cx.listener(move |this, _, _, cx| this.change(|filter| filter.state = state, cx))),
            );
        }
        if !self.tags.is_empty() {
            let shown = self.filter.tag.as_ref().map_or_else(|| say("allTags"), |tag| format!("#{tag}"));
            let tags = view_menu(cx, |this: &mut Self, _, cx| this.tag_choices(cx));
            menu = menu.separator().item(MenuItem::new(say("tags")).icon(Lucide::Tag).trailing(shown).submenu(tags));
        }
        menu = menu.separator().heading(t!("common.fields.sort"));
        for order in Order::ALL {
            menu = menu.item(
                MenuItem::choice(order_name(order), self.order == order)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_order(order, cx))),
            );
        }
        menu
    }

    fn tag_choices(&mut self, cx: &mut Context<Self>) -> Menu {
        let chosen = self.filter.tag.clone();
        let choice = |label: String, tag: Option<String>, cx: &mut Context<Self>| {
            MenuItem::choice(label, chosen == tag).on_click(cx.listener(move |this, _, _, cx| {
                let tag = tag.clone();
                this.change(|filter| filter.tag = tag, cx);
            }))
        };
        let mut menu = Menu::new().item(choice(say("allTags"), None, cx)).separator();
        for (tag, count) in self.tags.clone().iter().take(TAGS) {
            menu = menu.item(choice(format!("#{tag}"), Some(tag.clone()), cx).trailing(count.to_string()));
        }
        menu
    }

    /// The import whose versions are listed, with the way back to all.
    pub(super) fn import_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (_, title) = self.import.as_ref()?;
        let label = t!("desktop.ark.versions.ofImport", name = title);
        let chip = Chip::new("import", label).icon(Lucide::PackageOpen).selected(true).on_remove(cx.listener(
            |this, _, _, cx| {
                this.import = None;
                this.arrange(cx);
            },
        ));
        Some(div().flex().child(chip).into_any_element())
    }

    /// What can be done with several chosen versions.
    pub(super) fn chosen_bar(&mut self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if self.chosen.len() < 2 {
            return None;
        }
        let targets = self.targets();
        let usable = |enabled: bool| {
            let versions = targets.iter().filter(move |version| version.enabled == enabled && !version.part.is_empty());
            versions.map(|version| version.owner.clone()).collect::<Vec<_>>()
        };
        let all: Vec<ModName> = targets.iter().map(|version| version.owner.clone()).collect();
        let pinned = all.iter().all(|name| {
            self.named(name).and_then(|row| row.facts.as_ref()).is_some_and(|facts| facts.pinned)
        });
        let running = self.operations.read(cx).is_running("many");
        let switch = |id: &'static str, label: String, r#use: Vec<ModName>, release: Vec<ModName>| {
            let (operations, focus) = (self.operations.clone(), self.list.focus_handle());
            Button::new(id, label).loading(running).disabled(r#use.is_empty() && release.is_empty()).on_click(
                move |_, window, cx| {
                    let (r#use, release) = (r#use.clone(), release.clone());
                    // The button has nothing left to do and would keep the keys from the list.
                    focus.focus(window, cx);
                    operations.update(cx, |operations, cx| operations.switch_many(r#use, release, window, cx));
                },
            )
        };
        let count = t!("desktop.ark.versions.chosen", count = targets.len());
        let pin = if pinned { "characters.actions.unpin" } else { "characters.actions.pinShort" };
        let (exported, operations) = (all.clone(), self.operations.clone());
        let bar = div()
            .h(height::CONTROL)
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                IconButton::new("none", Lucide::X, t!("common.actions.cancel"))
                    .on_click(cx.listener(|this, _, _, cx| this.choose_none(cx))),
            )
            .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(count))
            .child(
                Button::new("all", t!("common.actions.selectAll"))
                    .ghost()
                    .on_click(cx.listener(|this, _, _, cx| this.choose_all(cx))),
            )
            .child(switch("use", t!("arknights.parts.use"), usable(false), Vec::new()))
            .child(switch("release", say("release"), Vec::new(), usable(true)))
            .child(
                IconButton::new("tag", Lucide::Tag, say("tags"))
                    .filled()
                    .menu(view_menu(cx, |this: &mut Self, _, cx| this.tag_menu(cx))),
            )
            .child(IconButton::new("pin", if pinned { Lucide::PinOff } else { Lucide::Pin }, t!(pin)).filled().on_click(
                move |_, window, cx| {
                    let names = all.clone();
                    quietly(move || arknights_pin_versions(&names, !pinned), window, cx);
                },
            ))
            .child(
                IconButton::new("export", Lucide::Upload, t!("desktop.ark.export.version"))
                    .filled()
                    .on_click(move |_, window, cx| export::open(exported.clone(), window, cx)),
            )
            .child(
                IconButton::new("remove", Lucide::Trash, t!("common.actions.recycle")).filled().danger().on_click(
                    move |_, window, cx| {
                        let targets: Vec<VersionRef> = targets.clone();
                        operations.update(cx, |operations, cx| operations.remove(targets, window, cx));
                    },
                ),
            );
        Some(bar)
    }

    /// The same as the bar offers, for a click with the right button on the selection.
    pub(super) fn chosen_menu(&mut self, cx: &mut Context<Self>) -> Menu {
        let targets = self.targets();
        let usable = |enabled: bool| {
            let versions = targets.iter().filter(move |version| version.enabled == enabled && !version.part.is_empty());
            versions.map(|version| version.owner.clone()).collect::<Vec<_>>()
        };
        let (off, on) = (usable(false), usable(true));
        let all: Vec<ModName> = targets.iter().map(|version| version.owner.clone()).collect();
        let (first, second, third) = (self.operations.clone(), self.operations.clone(), self.operations.clone());
        Menu::new()
            .title(t!("desktop.ark.versions.chosen", count = targets.len()))
            .item(MenuItem::new(t!("arknights.parts.use")).icon(Lucide::Check).disabled(off.is_empty()).on_click(
                move |_, window, cx| {
                    let off = off.clone();
                    first.update(cx, |operations, cx| operations.switch_many(off, Vec::new(), window, cx));
                },
            ))
            .item(MenuItem::new(say("release")).icon(Lucide::CircleOff).disabled(on.is_empty()).on_click(
                move |_, window, cx| {
                    let on = on.clone();
                    second.update(cx, |operations, cx| operations.switch_many(Vec::new(), on, window, cx));
                },
            ))
            .separator()
            .item(
                MenuItem::new(say("tags"))
                    .icon(Lucide::Tag)
                    .submenu(view_menu(cx, |this: &mut Self, _, cx| this.tag_menu(cx))),
            )
            .item(
                MenuItem::new(t!("desktop.ark.export.version"))
                    .icon(Lucide::Upload)
                    .on_click(move |_, window, cx| export::open(all.clone(), window, cx)),
            )
            .separator()
            .item(
                MenuItem::new(t!("common.actions.recycle")).icon(Lucide::Trash).shortcut("Del").danger().on_click(
                    move |_, window, cx| {
                        let targets = targets.clone();
                        third.update(cx, |operations, cx| operations.remove(targets, window, cx));
                    },
                ),
            )
    }

    /// Adds a tag to the chosen versions, or takes one from all of them.
    fn tag_menu(&mut self, _: &mut Context<Self>) -> Menu {
        let names: Vec<ModName> = self.targets().into_iter().map(|version| version.owner).collect();
        let has = |tag: &String| {
            let rows = names.iter().filter_map(|name| self.named(name));
            rows.filter(|row| row.facts.as_ref().is_some_and(|facts| facts.tags.contains(tag))).count()
        };
        let new = names.clone();
        let mut menu = Menu::new().item(
            MenuItem::new(say("newTag"))
                .icon(Lucide::Plus)
                .on_click(move |_, window, cx| ask_tag(new.clone(), window, cx)),
        );
        if !self.tags.is_empty() {
            menu = menu.separator();
        }
        for (tag, _) in self.tags.iter().take(TAGS) {
            let everywhere = has(tag) == names.len();
            let (names, tag) = (names.clone(), tag.clone());
            menu = menu.item(MenuItem::check(format!("#{tag}"), everywhere).on_click(move |_, window, cx| {
                let (names, tags) = (names.clone(), vec![tag.clone()]);
                let edit = if everywhere {
                    Edit { remove_tags: tags, ..Default::default() }
                } else {
                    Edit { add_tags: tags, ..Default::default() }
                };
                quietly(move || arknights_edit_versions(&names, &edit), window, cx);
            }));
        }
        menu
    }
}

fn ask_tag(names: Vec<ModName>, window: &mut Window, cx: &mut App) {
    let state = cx.new(|cx| InputState::new(window, cx).placeholder(say("tagHint")));
    let focus = state.read(cx).focus_handle(cx);
    let shown = state.clone();
    Dialog::new(say("newTag"))
        .subtitle(t!("desktop.ark.versions.chosen", count = names.len()))
        .small()
        .focus(&focus)
        .body_with(move |_, _| TextField::of(&shown).max_length(200))
        .buttons(move |_, cx| {
            let text = state.read(cx).value().trim().to_owned();
            let names = names.clone();
            vec![
                DialogButton::cancel(),
                DialogButton::new(t!("common.actions.save")).primary().disabled(text.is_empty()).on_click(
                    move |window, cx| {
                        let tags = text.split([',', '，', '、']).map(str::to_owned).collect();
                        let (names, edit) = (names.clone(), Edit { add_tags: tags, ..Default::default() });
                        quietly(move || arknights_edit_versions(&names, &edit), window, cx);
                    },
                ),
            ]
        })
        .open(window, cx);
}
