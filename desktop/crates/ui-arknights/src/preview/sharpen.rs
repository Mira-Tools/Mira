//! Enlarged pictures for what the user looks at. The plain picture is shown at once. What the
//! texture store has follows right away, and what it lacks is made one preview after the other:
//! the one under the pointer first, then the others in the order they came.

use std::{collections::HashSet, path::PathBuf};

use qaqr_core::{
    api::{
        arknights::{ENHANCED, EnhancePage, HdMode, arknights_enhance_first, arknights_enhance_forget},
        arknights_preview::{Enlarged, Wanted, arknights_preview_enlarged},
    },
    error::Result,
    games::arknights::preview::enlarged::stored_file,
    task,
};
use qaqr_ui::prelude::*;

use super::texture::Sheet;

/// What waits for its enlarged pages, and how to tell it.
pub(crate) struct Order {
    /// Who asked, and for which of its pictures. One order of each is kept.
    pub view: EntityId,
    pub part: usize,
    pub mode: HdMode,
    pub rows: Vec<EnhancePage>,
    /// Called with the file of each finished page, or without one when it could not be made.
    pub ready: Box<dyn Fn(&str, Option<PathBuf>, &mut App)>,
}

struct Open {
    order: Order,
    left: HashSet<String>,
    is_asked: bool,
}

/// The orders of all previews. One at a time is with the enlarging service.
#[derive(Default)]
pub(crate) struct Sharpener {
    open: Vec<Open>,
    listening: bool,
}

impl Global for Sharpener {}

/// Finds the enlarged versions of pictures, on a worker.
pub(crate) fn find(sheets: &[Sheet], mode: HdMode) -> Result<Vec<Enlarged>> {
    let wanted: Vec<_> = sheets
        .iter()
        .map(|sheet| Wanted { page: sheet.page.clone(), bundle: sheet.bundle.clone(), atlas: sheet.atlas.clone() })
        .collect();
    arknights_preview_enlarged(&wanted, mode)
}

impl Sharpener {
    /// Has pages made for a preview.
    pub fn order(order: Order, cx: &mut App) {
        let own = cx.default_global::<Self>();
        own.open.retain(|open| (open.order.view, open.order.part) != (order.view, order.part));
        if order.rows.is_empty() {
            return Self::next(cx);
        }
        let left = order.rows.iter().map(|row| row.key.clone()).collect();
        own.open.push(Open { order, left, is_asked: false });
        if !std::mem::replace(&mut own.listening, true) {
            let mut finished = ENHANCED.stream();
            cx.spawn(async move |cx| {
                while let Some(page) = finished.next().await {
                    cx.update(|cx| {
                        let file = stored_file(&page.key).filter(|_| page.error.is_none());
                        Self::finish(&page.key, file, cx);
                    });
                }
            })
            .detach();
        }
        Self::next(cx);
    }

    /// The preview the user points at comes next. What is being made is finished first.
    pub fn prefer(view: EntityId, cx: &mut App) {
        let own = cx.default_global::<Self>();
        if let Some(at) = own.open.iter().position(|open| open.order.view == view && !open.is_asked) {
            let open = own.open.remove(at);
            let place = own.open.iter().take_while(|open| open.is_asked).count();
            own.open.insert(place, open);
        }
    }

    /// Takes the orders of a preview back.
    pub fn forget(view: EntityId, cx: &mut App) {
        let own = cx.default_global::<Self>();
        let (gone, open): (Vec<_>, Vec<_>) = std::mem::take(&mut own.open).into_iter().partition(|open| open.order.view == view);
        own.open = open;
        let keys: Vec<String> = gone.into_iter().filter(|open| open.is_asked).flat_map(|open| open.left).collect();
        if !keys.is_empty() {
            task::detach("forget enlarging", move || arknights_enhance_forget(&keys));
        }
        Self::next(cx);
    }

    /// Whether pages for this preview are being made now.
    pub fn is_working_for(view: EntityId, cx: &App) -> bool {
        cx.try_global::<Self>().is_some_and(|own| own.open.iter().any(|open| open.order.view == view && open.is_asked))
    }

    fn next(cx: &mut App) {
        let own = cx.default_global::<Self>();
        if own.open.iter().any(|open| open.is_asked) {
            return;
        }
        let Some(open) = own.open.first_mut() else { return };
        open.is_asked = true;
        let (view, rows, mode) = (open.order.view, open.order.rows.clone(), open.order.mode);
        cx.notify(view);
        cx.spawn(async move |cx| {
            let asked = task::attempt(move || arknights_enhance_first(rows, mode)).await;
            if let Err(error) = asked {
                log::info!("pictures of a preview are not enlarged: {error:#}");
                cx.update(|cx| {
                    // Without an engine nothing of what waits can be made.
                    cx.default_global::<Self>().open.clear();
                    cx.notify(view);
                });
            }
        })
        .detach();
    }

    fn finish(key: &str, file: Option<PathBuf>, cx: &mut App) {
        // The same page can be shown by several previews, such as a card and the full window.
        let mut told = Vec::new();
        for open in &mut cx.default_global::<Self>().open {
            if open.left.remove(key) {
                told.push((open.order.view, open.order.part));
            }
        }
        for (view, part) in told {
            let own = cx.default_global::<Self>();
            let Some(at) = own.open.iter().position(|open| (open.order.view, open.order.part) == (view, part)) else { continue };
            let open = own.open.remove(at);
            (open.order.ready)(key, file.clone(), cx);
            if open.left.is_empty() {
                cx.notify(view);
            } else {
                let own = cx.default_global::<Self>();
                own.open.insert(at.min(own.open.len()), open);
            }
        }
        Self::next(cx);
    }
}
