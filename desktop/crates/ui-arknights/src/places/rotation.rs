//! Versions that take turns: every pool with its entries, when it changes, and a way to change now.

mod limits;
mod pools;

use std::{collections::HashSet, rc::Rc};

use qaqr_core::{
    api::{
        arknights::ModName,
        arknights_preview::PreviewSource,
        arknights_sets::{self as api, Entry, Pool, When},
    },
    games::arknights::{identity::PartSet, layout::version_label},
};
use qaqr_ui::{label::tooltip, prelude::*};

pub use pools::{add_menu, part_item};
use pools::{Pools, change, turn};

use super::Place;
use crate::{
    library::{ArknightsLibrary, Directory},
    page::{Links, Target},
    part::Hd,
    thumb::{Subject, Thumb, mod_source},
};

const TILE: Pixels = px(132.);
const PICTURE: Pixels = px(150.);
/// What can be chosen between two turns.
const HOURS: [u32; 7] = [1, 2, 3, 6, 12, 24, 72];

pub struct RotationPage {
    links: Links,
    pools: Entity<Pools>,
    library: Entity<ArknightsLibrary>,
    /// What `tiles` was made of.
    known: Option<Rc<Vec<Pool>>>,
    directory: Rc<Directory>,
    /// The entries of each pool as they are drawn.
    tiles: Vec<Vec<Tile>>,
}

/// An entry as it is drawn.
struct Tile {
    title: SharedString,
    /// How many parts it changes, when several.
    parts: usize,
    /// Where its picture is, and of which part.
    picture: Option<(PreviewSource, String)>,
    missing: bool,
    is_shown: bool,
}

impl RotationPage {
    pub fn new(links: Links, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let (pools, library) = (Pools::global(cx), ArknightsLibrary::global(cx));
        cx.observe(&pools, |this, _, cx| this.arrange(cx)).detach();
        cx.observe(&library, |this, _, cx| this.arrange(cx)).detach();
        let mut this = Self { links, pools, library, known: None, directory: Rc::default(), tiles: Vec::new() };
        this.arrange(cx);
        this
    }

    /// Looks the entries up in the library when either is another one.
    fn arrange(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let (pools, library) = (self.pools.read(cx), self.library.read(cx));
        let Some(all) = pools.all() else { return };
        let same = self.known.as_ref().is_some_and(|known| Rc::ptr_eq(known, all));
        if same && Rc::ptr_eq(&self.directory, library.directory()) {
            return;
        }
        self.directory = library.directory().clone();
        // Before the library was read nothing can be said to be missing.
        self.tiles = all.iter().map(|pool| Self::tiles(pool, &self.directory, library.has_mods())).collect();
        self.known = Some(all.clone());
    }

    fn save(pool: Pool, window: &mut Window, cx: &mut App) {
        change(move || api::arknights_save_pool(pool).map(drop), window, cx);
    }

    fn tiles(pool: &Pool, directory: &Directory, is_read: bool) -> Vec<Tile> {
        let parts: PartSet = pool.parts.iter().collect();
        let used = directory.mods.iter().filter(|entry| entry.enabled && entry.bundles.iter().any(|part| parts.has(&part.key)));
        let used: HashSet<ModName> = used.map(|entry| ModName::new(&entry.character_name, &entry.mod_name)).collect();
        let tile = |entry: &Entry| {
            let known: Vec<_> = entry.versions.iter().map(|name| directory.game_mod(name)).collect();
            let first = known.first().copied().flatten();
            let part = first.and_then(|found| found.bundles.iter().find(|part| parts.has(&part.key)));
            let key = part.map(|part| part.key.clone()).or_else(|| pool.parts.first().cloned());
            let picture = key.map(|part| {
                let bundle = part.split("::").next().unwrap_or_default().to_owned();
                let source = match entry.versions.first() {
                    Some(name) => mod_source(name.clone()),
                    None => PreviewSource::Bundle { bundle, effective: false },
                };
                (source, part)
            });
            let title = match (entry.versions.first(), first) {
                (None, _) => t!("arknights.parts.gameVersion"),
                (Some(_), Some(found)) if !found.display_name.is_empty() => found.display_name.clone(),
                (Some(name), _) => version_label(&name.mod_name).to_owned(),
            };
            Tile {
                title: title.into(),
                parts: entry.versions.len(),
                picture,
                missing: is_read && known.iter().any(Option::is_none),
                is_shown: entry.versions.len() == used.len() && entry.versions.iter().all(|name| used.contains(name)),
            }
        };
        pool.entries.iter().map(tile).collect()
    }

    fn entry(&self, pool: &Pool, entry: &Entry, tile: &Tile, hd: &Hd, tokens: &Tokens) -> AnyElement {
        let limits = limits::describe(entry);
        let rests = !entry.is_permitted_now();
        let note = match (tile.missing, &limits) {
            (true, _) => Some(t!("desktop.ark.rotation.missing")),
            (false, Some(limits)) => Some(limits.clone()),
            (false, None) => (tile.parts > 1).then(|| t!("desktop.ark.rotation.parts", count = tile.parts)),
        };
        let menu = {
            let (pool, entry, title) = (pool.clone(), entry.clone(), tile.title.clone());
            move |_: &mut Window, _: &mut App| {
                let (limited, known, title) = (pool.clone(), entry.clone(), title.clone());
                let (shorter, gone) = (pool.clone(), entry.id.clone());
                Menu::new()
                    .item(
                        MenuItem::new(t!("desktop.ark.rotation.limits"))
                            .icon(Lucide::Clock)
                            .on_click(move |_, window, cx| limits::ask(limited.clone(), &known, title.clone(), window, cx)),
                    )
                    .separator()
                    .item(MenuItem::new(t!("desktop.ark.rotation.take")).icon(Lucide::Minus).on_click(
                        move |_, window, cx| {
                            let mut pool = shorter.clone();
                            pool.entries.retain(|entry| entry.id != gone);
                            Self::save(pool, window, cx);
                        },
                    ))
            }
        };
        let (hint, context) = (tile.title.clone(), menu.clone());
        let picture = tile.picture.clone();
        let subject = picture.map(|(source, part)| Subject::Part { source, enhanced: hd.part(&part), part });
        let (first, links) = (entry.versions.first().filter(|_| !tile.missing).cloned(), self.links.clone());
        div()
            .id(SharedString::from(entry.id.clone()))
            .group("entry")
            .w(TILE)
            .flex()
            .flex_col()
            .gap(px(6.))
            .context_menu(context)
            .when_some(first, |place, name| {
                place.cursor_pointer().on_click(move |_, window, cx| {
                    let (target, focus) = Target::of_mod(&name, cx);
                    (links.open.clone())(target, focus, window, cx);
                })
            })
            .child(
                div()
                    .relative()
                    .h(PICTURE)
                    .rounded(radius::CARD)
                    .border_2()
                    .border_color(if tile.is_shown { tokens.accent } else { transparent_black() })
                    .p(px(2.))
                    .when(tile.missing || rests, |place| place.opacity(0.45))
                    .child(Thumb::new(subject, Lucide::Gamepad2).corner(radius::CARD - px(4.)))
                    .child(div().absolute().top(px(6.)).right(px(6.)).opacity(0.).group_hover("entry", |style| style.opacity(1.)).child(
                        IconButton::new("more", Lucide::Ellipsis, t!("common.actions.more")).small().on_image().menu(menu).align_end(),
                    )),
            )
            .child(
                div()
                    .min_w_0()
                    .child(div().truncate().child(tile.title.clone()))
                    .children(note.map(|note| {
                        let color = if tile.missing { tokens.warning } else { tokens.fg3 };
                        div().truncate().text_size(text::SMALL).text_color(color).child(note)
                    })),
            )
            .tooltip(tooltip(limits.map_or(hint.clone(), |limits| format!("{hint}\n{limits}").into())))
            .into_any_element()
    }

    /// The tile that adds further versions of the same parts.
    fn adder(pool: &Pool, directory: &Rc<Directory>, tokens: &Tokens) -> AnyElement {
        let (pool, directory) = (pool.clone(), directory.clone());
        div()
            .w(TILE)
            .h(PICTURE)
            .flex()
            .items_center()
            .justify_center()
            .rounded(radius::CARD)
            .bg(tokens.control)
            .child(IconButton::new("add", Lucide::Plus, t!("desktop.ark.rotation.addEntry")).size(px(40.)).menu(
                move |_, _| {
                    let parts: PartSet = pool.parts.iter().collect();
                    let is_new = |name: &ModName| !pool.entries.iter().any(|entry| entry.versions.contains(name));
                    let added = |entry: Entry| {
                        let pool = pool.clone();
                        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                            let mut pool = pool.clone();
                            pool.entries.push(entry.clone());
                            Self::save(pool, window, cx);
                        }
                    };
                    let found = directory.mods.iter().filter(|entry| entry.bundles.iter().any(|part| parts.has(&part.key)));
                    let found = found.filter_map(|entry| {
                        let name = ModName::new(&entry.character_name, &entry.mod_name);
                        let title = match entry.display_name.is_empty() {
                            true => version_label(&entry.mod_name).to_owned(),
                            false => entry.display_name.clone(),
                        };
                        let part = name.mod_name.split('›').rev().nth(1).unwrap_or_default().to_owned();
                        is_new(&name).then(|| MenuItem::new(title).trailing(part).on_click(added(Entry::new(vec![name]))))
                    });
                    let found: Vec<_> = found.collect();
                    let has_original = pool.entries.iter().any(|entry| entry.versions.is_empty());
                    let original = MenuItem::new(t!("arknights.parts.gameVersion"))
                        .icon(Lucide::Gamepad2)
                        .disabled(has_original)
                        .on_click(added(Entry::new(Vec::new())));
                    Menu::new().item(original).separator().items(found)
                },
            ))
            .into_any_element()
    }

    /// When a pool changes.
    fn when(pool: &Pool) -> impl IntoElement + use<> {
        #[derive(Clone, Copy, PartialEq)]
        enum Kind {
            Start,
            Every,
            Hand,
        }
        let kind = match pool.when {
            When::Start => Kind::Start,
            When::Every { .. } => Kind::Every,
            When::Hand => Kind::Hand,
        };
        let changed = pool.clone();
        let choice = Segmented::new("when", kind)
            .small()
            .option(Kind::Start, t!("desktop.ark.rotation.atStart"))
            .option(Kind::Every, t!("desktop.ark.rotation.every"))
            .option(Kind::Hand, t!("desktop.ark.rotation.byHand"))
            .on_change(move |kind: &Kind, window, cx| {
                let when = match kind {
                    Kind::Start => When::Start,
                    Kind::Every => When::Every { hours: 24 },
                    Kind::Hand => When::Hand,
                };
                Self::save(Pool { when, ..changed.clone() }, window, cx);
            });
        let hours = match pool.when {
            When::Every { hours } => {
                let changed = pool.clone();
                let known = HOURS.into_iter().chain((!HOURS.contains(&hours)).then_some(hours));
                let select = known.fold(Select::new("hours", hours).small().width(px(112.)), |select, hours| {
                    select.option(hours, t!("desktop.ark.rotation.hourCount", count = hours))
                });
                Some(select.on_change(move |hours: &u32, window, cx| {
                    Self::save(Pool { when: When::Every { hours: *hours }, ..changed.clone() }, window, cx);
                }))
            }
            _ => None,
        };
        div().flex().flex_none().items_center().gap(px(8.)).children(hours).child(choice)
    }

    fn pool(&self, pool: &Pool, tiles: &[Tile], cx: &mut App) -> AnyElement {
        let tokens = cx.tokens().clone();
        let hd = Hd::of(cx);
        let about = self.pools.read(cx).about(pool);
        let (turning, busy) = (self.pools.read(cx).is_turning(Some(&pool.id)), self.pools.read(cx).is_busy());
        let entries = pool.entries.iter().zip(tiles);
        let entries: Vec<_> = entries.map(|(entry, tile)| self.entry(pool, entry, tile, &hd, &tokens)).collect();
        let (switched, next, menu) = (pool.clone(), pool.id.clone(), pool.clone());
        div()
            .id(SharedString::from(pool.id.clone()))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.))
                    .child(Switch::new("on", pool.on).on_change(move |on, window, cx| {
                        Self::save(Pool { on: *on, ..switched.clone() }, window, cx);
                    }))
                    .child(
                        div()
                            .id("about")
                            .flex_1()
                            .min_w(px(120.))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(text::LARGE)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if pool.on { tokens.fg } else { tokens.fg3 })
                                    .child(pool.name.clone()),
                            )
                            .child(div().truncate().text_size(text::SMALL).text_color(tokens.fg3).child(about.clone()))
                            .tooltip(tooltip(about)),
                    )
                    .child(Self::when(pool))
                    .child(
                        IconButton::new("next", Lucide::Shuffle, t!("desktop.ark.rotation.next"))
                            .filled()
                            .loading(turning)
                            .disabled(busy || pool.entries.len() < 2)
                            .on_click(move |_, window, cx| turn(Some(next.clone()), window, cx)),
                    )
                    .child(
                        IconButton::new("pool menu", Lucide::Ellipsis, t!("common.actions.more"))
                            .menu(move |_, _| pool_menu(&menu))
                            .align_end(),
                    ),
            )
            .child(div().flex().flex_wrap().gap(px(12.)).children(entries).child(Self::adder(pool, &self.directory, &tokens)))
            .into_any_element()
    }
}

fn pool_menu(pool: &Pool) -> Menu {
    let (renamed, removed) = (pool.clone(), pool.clone());
    Menu::new()
        .item(
            MenuItem::new(t!("common.actions.rename"))
                .icon(Lucide::Pencil)
                .on_click(move |_, window, cx| rename(renamed.clone(), window, cx)),
        )
        .separator()
        .item(MenuItem::new(t!("common.actions.delete")).icon(Lucide::Trash).danger().on_click(move |_, window, cx| {
            let id = removed.id.clone();
            Question::new(t!("desktop.ark.rotation.remove", name = removed.name))
                .detail(t!("desktop.ark.rotation.removeDetail"))
                .danger()
                .action(t!("common.actions.delete"))
                .then(window, cx, move |window, cx| change(move || api::arknights_remove_pool(&id), window, cx));
        }))
}

fn rename(pool: Pool, window: &mut Window, cx: &mut App) {
    let state = cx.new(|cx| InputState::new(window, cx).default_value(pool.name.clone()));
    let focus = state.read(cx).focus_handle(cx);
    let shown = state.clone();
    Dialog::new(t!("common.actions.rename"))
        .small()
        .focus(&focus)
        .body_with(move |_, _| TextField::of(&shown).max_length(60))
        .buttons(move |_, cx| {
            let name = state.read(cx).value().trim().to_owned();
            let pool = Pool { name: name.clone(), ..pool.clone() };
            vec![
                DialogButton::cancel(),
                DialogButton::new(t!("common.actions.save")).primary().disabled(name.is_empty()).on_click(
                    move |window, cx| RotationPage::save(pool.clone(), window, cx),
                ),
            ]
        })
        .open(window, cx);
}

impl Render for RotationPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = cx.tokens().clone();
        let pools = self.pools.read(cx);
        let (turning, busy) = (pools.is_turning(None), pools.is_busy());
        let all = self.known.clone();
        let has_on = all.as_ref().is_some_and(|all| all.iter().any(|pool| pool.on));
        let next = IconButton::new("next all", Lucide::Shuffle, t!("desktop.ark.rotation.nextAll"))
            .loading(turning)
            .disabled(busy || !has_on)
            .on_click(|_, window, cx| turn(None, window, cx));
        let bar = Place::Rotation.bar(None, vec![next.into_any_element()], &self.links, cx);
        let page = ScrollPage::new("rotation").bar(bar);
        let page = match all {
            None => page.children((0..2).map(|_| Skeleton::new().height(px(220.)).corner(radius::CARD))),
            Some(all) if all.is_empty() => page.child(
                EmptyState::new(Lucide::Shuffle, t!("desktop.ark.rotation.empty"))
                    .detail(t!("desktop.ark.rotation.emptyDetail")),
            ),
            Some(all) => {
                let sections: Vec<_> = all.iter().zip(&self.tiles).map(|(pool, tiles)| self.pool(pool, tiles, cx)).collect();
                let sections = sections.into_iter().enumerate().map(|(at, section)| {
                    let line = (at > 0).then(|| div().h(px(1.)).bg(tokens.line));
                    div().flex().flex_col().gap(px(20.)).children(line).child(section)
                });
                page.child(div().flex().flex_col().gap(px(20.)).children(sections))
            }
        };
        Place::Rotation.island(page, cx)
    }
}
