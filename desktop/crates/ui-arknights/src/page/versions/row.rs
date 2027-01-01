//! One version as a row: its picture, what it is of, when it came, what it takes, and its state.

use qaqr_core::{
    api::arknights::ModName,
    games::arknights::view::{
        listed::Tab,
        parts::Kind,
        versions::{Order, Row},
    },
    view::dates,
};
use qaqr_ui::{label::tooltip, prelude::*};

use super::{ROW, Versions, row_ref};
use crate::{
    places::bytes,
    round::{Use, round},
    thumb::{Subject, Thumb, part_icon},
};

const PICTURE: Pixels = px(44.);
/// Tags shown in a row before the rest is only counted.
const TAGS: usize = 3;

/// The day alone; the time of day is in the details.
fn day(at: i64) -> String {
    let text = dates::from_millis(at);
    text.split_once(' ').map_or(text.clone(), |(day, _)| day.to_owned())
}

impl Versions {
    pub(super) fn row(&mut self, at: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.row_at(at).cloned() else { return div().into_any_element() };
        let tokens = cx.tokens().clone();
        let (chosen, several) = (self.chosen.contains(&row.owner), self.chosen.len() > 1);
        let has_problem = self.problems.contains(&row.owner);
        let links = self.links.clone();
        let (operations, version) = (self.operations.clone(), row_ref(&row));
        // A menu over the selection is about all of it, as in Explorer.
        let of_all = (several && chosen).then(|| view_menu(cx, |this: &mut Self, _, cx| this.chosen_menu(cx)));
        let menu = move |window: &mut Window, cx: &mut App| match &of_all {
            Some(menu) => menu(window, cx),
            None => operations.update(cx, |operations, cx| operations.menu(&version, &links, cx)),
        };
        div()
            .id("version")
            .group("version")
            .size_full()
            .h(ROW)
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(px(11.))
            .cursor_pointer()
            .map(|line| if chosen { line.bg(tokens.accent_soft) } else { line.hover(|style| style.bg(tokens.hover)) })
            .child(self.picture(at, &row, chosen, several, cx))
            .child(self.words(&row, has_problem, chosen, cx))
            .children(self.numbers(&row, &tokens))
            .child(self.state(&row, cx))
            .context_menu(menu)
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if event.click_count() == 2 {
                    this.open(at, window, cx);
                } else {
                    this.pick(at, event.modifiers(), window, cx);
                }
            }))
            .into_any_element()
    }

    /// The cover, with a box to choose the row while several are or the pointer is over it.
    fn picture(
        &self,
        at: usize,
        row: &Row,
        chosen: bool,
        several: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let tokens = cx.tokens().clone();
        let subject = Subject::Mod { owner: row.owner.clone(), key: row.subject.clone(), story: None };
        let sound = row.tab == Tab::Audio;
        let empty = if sound { Lucide::Music2 } else { part_icon(Kind::Other) };
        div()
            .relative()
            .size(PICTURE)
            .flex_none()
            .child(Thumb::new((!sound).then_some(subject), empty).corner(px(9.)))
            .child(
                div()
                    .absolute()
                    .top(px(3.))
                    .left(px(3.))
                    .p(px(2.))
                    .rounded(px(6.))
                    .bg(tokens.raised)
                    .when(!several, |mark| mark.opacity(0.).group_hover("version", |style| style.opacity(1.)))
                    .child(Checkbox::new("choose", chosen).on_change(
                        cx.listener(move |this, _: &bool, window, cx| this.toggle_choice(at, window, cx)),
                    )),
            )
    }

    fn words(&self, row: &Row, has_problem: bool, chosen: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let tokens = cx.tokens().clone();
        let facts = row.facts.clone();
        let tags = facts.as_ref().map(|facts| facts.tags.clone()).unwrap_or_default();
        let more = tags.len().saturating_sub(TAGS);
        let pinned = facts.as_ref().is_some_and(|facts| facts.pinned);
        // A package with the name of the version says nothing new.
        let package = Some(row.package.as_str()).filter(|name| !name.is_empty() && *name != row.title);
        let note = [Some(row.place.as_str()), package].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        div()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .id("title")
                            .min_w_0()
                            .truncate()
                            .text_color(if chosen { tokens.accent_text } else { tokens.fg })
                            .font_weight(if chosen { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                            .child(row.title.clone())
                            .tooltip(tooltip(row.title.clone())),
                    )
                    .when(pinned, |line| line.child(icon(Lucide::Pin, px(13.), tokens.fg3)))
                    .when(has_problem, |line| {
                        line.child(
                            div()
                                .id("problem")
                                .flex_none()
                                .child(icon(Lucide::TriangleAlert, px(14.), tokens.warning))
                                .tooltip(tooltip(t!("desktop.ark.versions.problem"))),
                        )
                    })
                    .children(tags.into_iter().take(TAGS).map(|tag| {
                        div()
                            .flex_none()
                            .max_w(px(90.))
                            .truncate()
                            .text_size(text::TINY)
                            .text_color(tokens.fg3)
                            .child(format!("#{tag}"))
                    }))
                    .when(more > 0, |line| {
                        line.child(
                            div().flex_none().text_size(text::TINY).text_color(tokens.fg3).child(format!("+{more}")),
                        )
                    }),
            )
            .child(
                div()
                    .id("place")
                    .truncate()
                    .text_size(text::SMALL)
                    .text_color(tokens.fg3)
                    .tooltip(tooltip(note.clone()))
                    .child(note),
            )
    }

    /// A time and the size. The time is the one the list is ordered by.
    fn numbers(&self, row: &Row, tokens: &Tokens) -> [Div; 2] {
        let facts = row.facts.as_deref();
        let time = match self.order {
            Order::Used if row.enabled => t!("arknights.parts.inUse"),
            Order::Used => facts.map_or_else(String::new, |facts| {
                facts.used_at.map_or_else(|| t!("desktop.ark.versions.never"), day)
            }),
            _ => facts.map_or_else(String::new, |facts| day(facts.added_at)),
        };
        let size = facts.map_or_else(String::new, |facts| bytes(facts.size));
        let column = |width: Pixels, text: String| {
            div()
                .w(width)
                .flex_none()
                .flex()
                .justify_end()
                .text_size(text::SMALL)
                .text_color(tokens.fg3)
                .child(text)
        };
        [column(px(84.), time), column(px(72.), size)]
    }

    fn state(&self, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let tokens = cx.tokens().clone();
        if row.part.is_empty() {
            // Nothing in it the game can load.
            return div()
                .id("unusable")
                .w(px(32.))
                .flex_none()
                .flex()
                .justify_center()
                .child(icon(Lucide::EyeOff, px(16.), tokens.fg3))
                .tooltip(tooltip(t!("arknights.library.previewOnly")))
                .into_any_element();
        }
        let state = if row.enabled { Use::On } else { Use::Free };
        let color = state.color(&tokens);
        let running = self.operations.read(cx).is_running(&row.owner.id());
        let (owner, enable, operations): (ModName, bool, _) = (row.owner.clone(), !row.enabled, self.operations.clone());
        round("use", state.label(), color)
            .cursor_pointer()
            .hover(|style| style.bg(color.opacity(0.2)))
            .child(state.mark(running, &tokens))
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                operations.update(cx, |operations, cx| operations.toggle(owner.clone(), enable, window, cx));
            })
            .into_any_element()
    }
}
