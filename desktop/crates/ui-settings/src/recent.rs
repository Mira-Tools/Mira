//! The same list for the first start after an upgrade and the history in About.

use qaqr_core::api::{
    desktop,
    maintenance::{Change, Release, UpdateNotes},
};
use qaqr_ui::prelude::*;

use crate::work::act;

pub fn show_updates(notes: UpdateNotes, window: &mut Window, cx: &mut App) {
    let view = cx.new(|_| Recent { notes, expanded: None });
    Sheet::new(t!("desktop.settings.recentUpdates"))
        .icon(Lucide::Sparkles, Tone::Neutral)
        .width(px(560.))
        .body(view)
        .open(window, cx);
}

pub(crate) fn preview(release: &Release, window: &mut Window, cx: &mut App) -> AnyElement {
    let key = SharedString::from(format!("release-{}", release.version));
    let view = window.use_keyed_state(key, cx, |_, _| Recent {
        notes: UpdateNotes::preview(&release.version, &release.notes).unwrap_or_default(),
        expanded: None,
    });
    if view.read(cx).notes.releases.is_empty() {
        gpui_kit::component::text::TextView::markdown("release-notes", release.notes.clone()).into_any_element()
    } else {
        view.into_any_element()
    }
}

struct Recent {
    notes: UpdateNotes,
    expanded: Option<usize>,
}

fn lines(changes: &[Change]) -> Div {
    div().flex().flex_col().gap(px(10.)).children(changes.iter().map(|change| {
        div()
            .flex()
            .items_start()
            .gap(px(10.))
            .child(Badge::new(change.kind.clone()))
            .child(div().flex_1().min_w_0().text_size(text::BODY).line_height(px(20.)).child(change.text.clone()))
    }))
}

impl Render for Recent {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = cx.tokens().clone();
        let mut content = div().w_full().flex().flex_col().gap(px(22.));
        for (index, release) in self.notes.releases.iter().enumerate() {
            let url = release.details.clone();
            let head = div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(text::LARGE)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("v{}", release.version)),
                )
                .child(
                    Button::new(("details", index), t!("desktop.settings.updateDetails"))
                        .small()
                        .ghost()
                        .trailing(Lucide::ExternalLink)
                        .on_click(cx.listener(move |_, _, _, cx| {
                            let url = url.clone();
                            act(cx, move || desktop::open_external_url(&url), |_, _, _| ());
                        })),
                );
            content = content.child(div().flex().flex_col().gap(px(8.)).child(head).child(lines(&release.changes)));
        }
        if !self.notes.components.is_empty() {
            let mut components = div().flex().flex_col().border_t_1().border_color(tokens.line).pt(px(18.)).child(
                div()
                    .pb(px(8.))
                    .text_size(text::LARGE)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t!("desktop.settings.bundledUpdates")),
            );
            for (index, component) in self.notes.components.iter().enumerate() {
                let title = t!(
                    "desktop.settings.componentChange",
                    name = component.name,
                    from = component.from,
                    to = component.to
                );
                let expanded = self.expanded == Some(index);
                components = components.child(
                    Disclosure::new(("component", index), title)
                        .open(expanded)
                        .on_toggle(cx.listener(move |list, open: &bool, _, cx| {
                            list.expanded = open.then_some(index);
                            cx.notify();
                        }))
                        .when(expanded, |row| row.child(lines(&component.changes).pl(px(24.)).pb(px(12.)))),
                );
            }
            content = content.child(components);
        }
        content
    }
}
