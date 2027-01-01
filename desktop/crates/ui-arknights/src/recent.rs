//! What the game loaded last, to get from what is on its screen to the versions of it.

use std::rc::Rc;

use qaqr_core::{
    api::arknights::arknights_loaded,
    games::arknights::{
        service,
        view::recent::{self, Place, Recent},
    },
    task,
};
use qaqr_ui::prelude::*;

use crate::{
    library::ArknightsLibrary,
    page::{Links, Target},
};

const ROW: Pixels = px(54.);
const MOST: usize = 24;

struct List {
    links: Links,
    found: Option<Rc<Vec<Recent>>>,
    error: Option<SharedString>,
}

/// Whether the tools can say it.
pub fn is_offered() -> bool {
    service::supports_capability("loaded-bundles-v1")
}

/// Reads once, when it is opened.
pub fn open(links: Links, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| {
        let mut list = List { links, found: None, error: None };
        list.read(cx);
        list
    });
    let again = view.clone();
    Sheet::new(t!("desktop.arknights.recent.title"))
        .subtitle(t!("desktop.arknights.recent.subtitle"))
        .width(px(400.))
        .body(view)
        .buttons(move |_, _| {
            let again = again.clone();
            vec![
                DialogButton::new(t!("common.actions.refresh"))
                    .leading()
                    .keep_open()
                    .on_click(move |_, cx| again.update(cx, |list, cx| list.read(cx))),
                DialogButton::close(),
            ]
        })
        .open(window, cx);
}

impl List {
    fn read(&mut self, cx: &mut Context<Self>) {
        let library = ArknightsLibrary::global(cx);
        let directory = library.read(cx).directory().clone();
        let (book, operators) = (directory.book.clone(), directory.operators.clone());
        cx.spawn(async move |this, cx| {
            let found = task::attempt(move || Ok(recent::arrange(&arknights_loaded()?, &book, &operators, MOST))).await;
            let _ = this.update(cx, |this, cx| {
                match found {
                    Ok(found) => {
                        this.found = Some(Rc::new(found));
                        this.error = None;
                    }
                    Err(error) => this.error = Some(error.to_string().into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn row(&self, at: usize, entry: &Recent, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let tokens = cx.tokens().clone();
        let (symbol, target) = match &entry.place {
            Place::Operator(name) => (Lucide::UserRound, Target::Operator(name.clone().into())),
            Place::Story(id) => (Lucide::BookOpen, Target::Story(id.clone().into())),
            Place::Item(key) => {
                let id = qaqr_core::games::arknights::view::items::item_id(key);
                (Lucide::Shapes, Target::Item(id.into()))
            }
        };
        let links = self.links.clone();
        div()
            .id(("recent", at))
            .h(ROW)
            .w_full()
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(radius::CONTROL)
            .cursor_pointer()
            .hover(|style| style.bg(tokens.control_hover))
            .child(icon(symbol, px(18.), if entry.replaced { tokens.accent_text } else { tokens.fg3 }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().child(entry.title.clone()))
                    .child(div().truncate().text_size(text::SMALL).text_color(tokens.fg3).child(entry.note.clone())),
            )
            .when(entry.alive, |row| row.child(Badge::new(t!("desktop.arknights.recent.shown")).tone(Tone::Success)))
            .on_click(move |_, window, cx| {
                close_layer(window, cx);
                (links.open)(target.clone(), None, window, cx);
            })
    }
}

impl Render for List {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = cx.tokens().clone();
        let view = div().w_full().flex().flex_col().gap(px(2.));
        if let Some(error) = &self.error {
            let list = cx.weak_entity();
            return view.child(InlineError::new(error.clone()).on_retry(move |_, cx| {
                let _ = list.update(cx, |list, cx| list.read(cx));
            }));
        }
        let Some(found) = self.found.clone() else {
            return view.child(div().text_color(tokens.fg2).child(Spinner::new()));
        };
        if found.is_empty() {
            return view.h(px(220.)).child(EmptyState::new(Lucide::Gamepad2, t!("desktop.arknights.recent.none")));
        }
        view.children(found.iter().enumerate().map(|(at, entry)| self.row(at, entry, cx)).collect::<Vec<_>>())
    }
}
