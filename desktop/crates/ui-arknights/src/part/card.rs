//! One version: its name, what can be done with it, and its preview.

use qaqr_core::{
    api::{arknights::ModName, arknights_preview::arknights_choose_voices},
    games::arknights::{view::parts::Version, voices},
    task,
};
use qaqr_ui::{label::tooltip, prelude::*};

use super::{Card, Hd, PartView};
use crate::{
    actions::{Operations, VersionRef, say_reload},
    compare,
    round::{self, Use, round},
};

const PADDING: Pixels = px(10.);
/// What a card is wider than its preview: the padding and the border.
pub(super) const SIDES: Pixels = px(22.);
const HEAD: Pixels = px(40.);
const GAP: Pixels = px(8.);
/// Everything of a card but its preview: the edge, the padding, the head and the gap below it.
pub(super) const FRAME: Pixels = px(70.);
/// A line below the preview that says why a version cannot be used, or what is folded into it.
const REMARK: Pixels = px(34.);

impl PartView {
    fn version_of(&self, card: &Card) -> Option<&Version> {
        if let Card::Version(id) = card { self.part.version(id) } else { None }
    }

    fn remark(&self, card: &Card) -> Option<String> {
        let version = self.version_of(card).filter(|version| version.is_blocked())?;
        Some(version.game_mod.issue.clone().unwrap_or_else(|| t!("arknights.parts.convertHint")))
    }

    fn group_of(&self, card: &Card) -> Option<&super::Group> {
        let Card::Version(id) = card else { return None };
        self.groups.iter().find(|group| group.base == *id && self.folded(group).next().is_some())
    }

    /// The room for remarks below the preview.
    pub(super) fn extra_height(&self, card: &Card) -> Pixels {
        let lines = usize::from(self.remark(card).is_some()) + usize::from(self.group_of(card).is_some());
        REMARK * lines as f32
    }

    pub(super) fn card(&mut self, index: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(card) = self.cards.get(index).cloned() else { return div().into_any_element() };
        let previewer = self.previewer(&card, cx);
        let tokens = cx.tokens().clone();
        let version = self.version_of(&card);
        let used = match &card {
            Card::Merged => true,
            Card::Original => self.part.effective().is_none(),
            Card::Version(_) => version.is_some_and(|version| version.enabled),
        };
        let (remark, group) = (self.remark(&card), self.group_line(&card, cx));
        div()
            .id("card")
            .size_full()
            .p(PADDING)
            .flex()
            .flex_col()
            .gap(GAP)
            .rounded(radius::CARD + px(2.))
            .bg(tokens.control)
            .border_1()
            .border_color(if used { tokens.accent.opacity(0.7) } else { tokens.line })
            .child(self.head(&card, used, cx))
            .child(
                div().relative().flex_1().min_h_0().child(AnyView::from(previewer).cached(filled())),
            )
            .children(remark.map(|remark| {
                div()
                    .h(REMARK - GAP)
                    .flex_none()
                    .flex()
                    .items_center()
                    .text_size(text::SMALL)
                    .text_color(tokens.warning)
                    .child(remark)
            }))
            .children(group)
            .into_any_element()
    }

    fn head(&self, card: &Card, used: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let tokens = cx.tokens().clone();
        let version = self.version_of(card).cloned();
        let (title, from) = match card {
            Card::Merged => {
                (t!("arknights.views.game"), Some(t!("arknights.parts.activeVersions", count = self.part.in_use())))
            }
            Card::Original => (t!("arknights.parts.gameVersion"), None),
            Card::Version(_) => {
                let version = version.as_ref();
                let title = version.map(|version| version.title().to_owned()).unwrap_or_default();
                let package = version.and_then(|version| version.game_mod.package_name.clone());
                let from = package.filter(|name| !name.is_empty() && *name != title);
                (title, from.map(|name| t!("arknights.version.package", name = name)))
            }
        };
        let title = SharedString::from(title);
        let menu = version.clone().map(|version| {
            let (part, links) = (self.part.clone(), self.links.clone());
            move |_: &mut Window, cx: &mut App| {
                Operations::global(cx).update(cx, |operations, cx| operations.menu(&VersionRef::of_card(&part, &version), &links, cx))
            }
        });
        let name = div()
            .id("name")
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .justify_center()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(
                        div()
                            .id("title")
                            .min_w_0()
                            .truncate()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title.clone())
                            .tooltip(tooltip(title)),
                    )
                    .children(menu.clone().map(|menu| {
                        IconButton::new("more", Lucide::Ellipsis, t!("arknights.version.more")).size(px(24.)).menu(menu)
                    })),
            )
            .children(from.map(|from| div().truncate().text_size(text::SMALL).text_color(tokens.fg3).child(from)));
        let head = div()
            .h(HEAD)
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(name)
            .children(self.actions(card, used, cx));
        match menu {
            Some(menu) => head.id("head").context_menu(menu).into_any_element(),
            None => head.into_any_element(),
        }
    }

    /// Compare, high resolution, use: round buttons of one size.
    fn actions(&self, card: &Card, used: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if *card == Card::Merged {
            return Vec::new();
        }
        let tokens = cx.tokens().clone();
        let version = self.version_of(card);
        let blocked = version.is_some_and(Version::is_blocked);
        let id = version.map(|version| version.id.clone());
        let operations = Operations::global(cx);
        // The cards follow a choice at once. Until they do, no other can be made from them.
        let busy = operations.read(cx).is_settling(&self.part);
        let running = operations.read(cx).is_running(id.as_deref().unwrap_or(&self.part.key));
        let mut buttons = Vec::new();
        if let Some(version) = version.filter(|_| !blocked)
            && let Some(languages) = self.languages(version, cx)
        {
            buttons.push(languages);
        }
        if self.can_compare() && !blocked {
            if !used {
                let id = id.clone();
                buttons.push(
                    round("compare", t!("arknights.parts.compare"), tokens.fg2)
                        .cursor_pointer()
                        .hover(|style| style.bg(tokens.accent_soft2))
                        .child(icon(Lucide::GitCompareArrows, px(17.), tokens.fg2))
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.compare(id.as_deref(), false, window, cx)),
                        )
                        .into_any_element(),
                );
            }
        }
        if self.has_pictures() && !blocked {
            let sharp = Hd::of(cx).part(&self.part.key);
            let (color, label) = if sharp {
                (tokens.success, "arknights.parts.compareHDOn")
            } else {
                (tokens.fg2, "arknights.parts.compareHDOff")
            };
            let id = id.clone();
            buttons.push(
                round("hd", t!(label), color)
                    .cursor_pointer()
                    .hover(|style| style.bg(color.opacity(0.2)))
                    .child(icon(Lucide::Hd, px(18.), color))
                    .on_click(cx.listener(move |this, _, window, cx| this.compare(id.as_deref(), true, window, cx)))
                    .into_any_element(),
            );
        }
        if blocked {
            return buttons;
        }
        let state = match (used, version.is_some()) {
            (true, true) => Use::On,
            (true, false) => Use::Fixed,
            (false, _) => Use::Free,
        };
        let color = state.color(&tokens);
        let mark = state.mark(running, &tokens);
        let active = state != Use::Fixed && !busy;
        buttons.push(
            round("use", state.label(), color)
                .child(mark)
                .when(busy && !running, |button| button.opacity(0.45))
                .when(active, |button| {
                    let part = self.part.clone();
                    button.cursor_pointer().hover(|style| style.bg(color.opacity(0.2))).on_click(
                        move |_, window, cx| {
                            operations.update(cx, |operations, cx| operations.choose(&part, id.as_deref(), window, cx));
                        },
                    )
                })
                .into_any_element(),
        );
        buttons
    }

    /// Which languages the recordings of a version are heard in, when there is a choice.
    fn languages(&self, version: &Version, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tokens = cx.tokens().clone();
        let (_, file) = voices::split(&self.part.bundle)?;
        let there: Vec<String> = self.scope.voices.of(file).into_iter().map(str::to_owned).collect();
        if there.len() < 2 {
            return None;
        }
        let holds = version.game_mod.bundles.iter().find(|own| voices::split(&own.bundle).is_some_and(|(_, own)| own == file))?;
        let chosen = version.game_mod.voice_folders.clone();
        let heard: Vec<String> = self.scope.voices.heard(&holds.bundle, chosen.as_deref());
        let heard: Vec<String> = heard.iter().filter_map(|own| Some(voices::split(own)?.0.to_owned())).collect();
        let owner = version.owner().clone();
        let menu = move |_: &mut Window, _: &mut App| {
            let usual = owner.clone();
            let choose = |folders: Option<Vec<String>>, owner: ModName| {
                move |_: &ClickEvent, window: &mut Window, cx: &mut App| choose_voices(owner.clone(), folders.clone(), window, cx)
            };
            let items = there.iter().map(|folder| {
                let is_heard = heard.contains(folder);
                let mut next: Vec<String> = heard.iter().filter(|own| *own != folder).cloned().collect();
                if !is_heard {
                    next.push(folder.clone());
                }
                let is_last = next.is_empty();
                let item = MenuItem::check(voices::language(folder), is_heard).disabled(is_last);
                item.on_click(choose(Some(next), owner.clone()))
            });
            Menu::new()
                .title(t!("desktop.arkPreview.voices.title"))
                .items(items)
                .separator()
                .item(MenuItem::choice(t!("desktop.arkPreview.voices.usual"), chosen.is_none()).on_click(choose(None, usual)))
        };
        let button = IconButton::new("languages", Lucide::Languages, t!("desktop.arkPreview.voices.title")).size(round::SIDE).menu(menu);
        Some(div().flex_none().rounded_full().bg(tokens.fg2.opacity(0.12)).child(button).into_any_element())
    }

    /// Opens the comparison of a version with the one in use, or with itself in both resolutions.
    fn compare(&self, chosen: Option<&str>, quality: bool, window: &mut Window, cx: &mut Context<Self>) {
        let sides = self.part.sides(chosen);
        if quality || sides[0] != sides[1] {
            compare::open(&self.part, &self.scope, sides, quality, window, cx);
        }
    }

    /// 「展开 3 个 MOD · 主画面相同」 below the version others look like.
    fn group_line(&self, card: &Card, cx: &mut Context<Self>) -> Option<AnyElement> {
        let group = self.group_of(card)?;
        let tokens = cx.tokens().clone();
        let open = self.expanded.contains(&group.base);
        let names: Vec<_> = self.folded(group).filter_map(|id| self.part.version(id)).map(Version::title).collect();
        let count = names.len();
        let base = group.base.clone();
        Some(
            div()
                .id("similar")
                .h(REMARK - GAP)
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(text::SMALL)
                .child(
                    Button::new(
                        "expand",
                        if open {
                            t!("arknights.parts.hideSimilar")
                        } else {
                            t!("arknights.parts.showSimilar", count = count)
                        },
                    )
                    .small()
                    .trailing(if open { Lucide::ChevronUp } else { Lucide::ChevronDown })
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_group(&base, cx))),
                )
                .child(div().min_w_0().truncate().text_color(tokens.fg3).child(format!(
                    "{} · {}",
                    t!(group.remark),
                    names.join(&t!("common.listSeparator"))
                )))
                .tooltip(tooltip(t!("arknights.parts.groupHint")))
                .into_any_element(),
        )
    }
}

/// Keeps the languages of a version and has the library read again.
fn choose_voices(owner: ModName, folders: Option<Vec<String>>, window: &mut Window, cx: &mut App) {
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        let done = task::attempt(move || arknights_choose_voices(&owner, folders.as_deref())).await;
        let _ = handle.update(cx, |_, window, cx| match done {
            Ok(reload) => say_reload(&reload, window, cx),
            Err(error) => Toast::error(&error).show_in(window, cx),
        });
    })
    .detach();
}

fn filled() -> StyleRefinement {
    let mut style = StyleRefinement::default();
    style.size.width = Some(relative(1.).into());
    style.size.height = Some(relative(1.).into());
    style
}
