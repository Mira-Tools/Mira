//! The round buttons beside a version, the same on its card and in lists.

use qaqr_ui::{label::tooltip, prelude::*};

pub const SIDE: Pixels = px(32.);

/// What the button that uses a version shows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Use {
    /// Can be taken into use.
    Free,
    /// In use, a click releases it.
    On,
    /// The game's own is in use because nothing else is.
    Fixed,
}

impl Use {
    pub fn label(self) -> String {
        t!(match self {
            Self::Free => "arknights.parts.use",
            Self::On => "arknights.parts.stopUsing",
            Self::Fixed => "arknights.parts.inUse",
        })
    }

    pub fn color(self, tokens: &Tokens) -> Hsla {
        if self == Self::Free { tokens.info } else { tokens.success }
    }

    /// An empty ring for what can be used, a tick for what is.
    pub fn mark(self, running: bool, tokens: &Tokens) -> AnyElement {
        let color = self.color(tokens);
        if running {
            return Spinner::new().color(color).into_any_element();
        }
        if self == Self::Free {
            return div().size(px(18.)).rounded_full().border_2().border_color(color).into_any_element();
        }
        div()
            .size(px(20.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(tokens.success)
            .child(icon(Lucide::Check, px(13.), white()))
            .into_any_element()
    }
}

pub fn round(id: &'static str, label: String, color: Hsla) -> Stateful<Div> {
    div()
        .id(id)
        .size(SIDE)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(color.opacity(0.12))
        .tooltip(tooltip(label))
}
