//! Pages of the library that are about no single thing of the game: earlier imports, the phone,
//! disk space, recent switches, rotation. Each is reached from the menus of the lists.

mod history;
mod imports;
pub(crate) mod rotation;
mod storage;
mod transfer;

use qaqr_ui::prelude::*;

pub(crate) use history::say_switched;
pub(crate) use rotation::{add_menu, part_item};
pub(crate) use storage::bytes;

use crate::page::Links;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    /// What was imported, and when.
    Imports,
    /// Versions to and from a phone in the same network.
    Transfer,
    Storage,
    /// Recent switches and restore points.
    History,
    /// Versions that take turns.
    Rotation,
}

impl Place {
    pub const ALL: [Self; 5] = [Self::Imports, Self::Transfer, Self::Storage, Self::History, Self::Rotation];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Imports => "imports",
            Self::Transfer => "transfer",
            Self::Storage => "storage",
            Self::History => "history",
            Self::Rotation => "rotation",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|place| place.id() == id)
    }

    pub fn title(self) -> String {
        t!(&format!("desktop.ark.{}.title", self.id()))
    }

    pub const fn icon(self) -> Lucide {
        match self {
            Self::Imports => Lucide::PackageOpen,
            Self::Transfer => Lucide::Smartphone,
            Self::Storage => Lucide::HardDrive,
            Self::History => Lucide::ListRestart,
            Self::Rotation => Lucide::Shuffle,
        }
    }

    /// The page. It is made anew each time it is opened and stops its work when it is left.
    pub(crate) fn open(self, links: Links, window: &mut Window, cx: &mut App) -> AnyView {
        match self {
            Self::Imports => cx.new(|cx| imports::ImportsPage::new(links, window, cx)).into(),
            Self::Transfer => cx.new(|cx| transfer::TransferPage::new(links, window, cx)).into(),
            Self::Storage => cx.new(|cx| storage::StoragePage::new(links, window, cx)).into(),
            Self::History => cx.new(|cx| history::HistoryPage::new(links, window, cx)).into(),
            Self::Rotation => cx.new(|cx| rotation::RotationPage::new(links, window, cx)).into(),
        }
    }

    /// The bar every such page has: the way back, its name, what it is about, and its tools.
    pub(crate) fn bar(
        self,
        note: Option<SharedString>,
        tools: Vec<AnyElement>,
        links: &Links,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let tokens = cx.tokens();
        let back = links.back.clone();
        div()
            .w_full()
            .min_h(height::CONTROL)
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                IconButton::new("back", Lucide::ArrowLeft, t!("common.actions.back"))
                    .on_click(move |_, window, cx| back(window, cx)),
            )
            .child(
                div()
                    .flex_none()
                    .font_family(theme::FONT_DISPLAY)
                    .text_size(text::TITLE)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.title()),
            )
            .children(note.map(|note| {
                div().min_w_0().truncate().text_size(text::SMALL).text_color(tokens.fg3).child(note)
            }))
            .child(div().flex_1())
            .children(tools)
    }

    /// The island the page fills, with its bar over content that scrolls.
    pub(crate) fn island(self, page: ScrollPage, cx: &App) -> AnyElement {
        div()
            .size_full()
            .overflow_hidden()
            .island(cx.tokens())
            .child(page.corner(radius::ISLAND - px(1.)))
            .into_any_element()
    }
}
