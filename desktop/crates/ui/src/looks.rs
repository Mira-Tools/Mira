//! What the pages for the looks of a game share, in the settings and in the in-game window.

use gpui_kit::{App, Div, FontWeight, ParentElement, Pixels, Styled, Window, div};
use qaqr_core::{
    api::spf::Performer,
    characters::images::ImageSource,
    t,
    view::character_list::cover_initials,
};

use crate::{
    check::{Chip, chips},
    dialog::Question,
    picture::Picture,
    theme::Tokens,
};

/// Tells what changing the running Silver Palace can mean for the account, and goes on when the player agrees.
pub fn ask(window: &mut Window, cx: &mut App, then: impl FnOnce(&mut Window, &mut App) + 'static) {
    ask_about(t!("desktop.spf.looks.riskText"), window, cx, then);
}

/// The same with what it is about in another game.
pub fn ask_about(risk: String, window: &mut Window, cx: &mut App, then: impl FnOnce(&mut Window, &mut App) + 'static) {
    Question::new(t!("desktop.spf.looks.riskTitle"))
        .detail(risk)
        .action(t!("desktop.spf.looks.riskAction"))
        .warning()
        .then(window, cx, then)
}

/// A character's face, or the first letters of its name.
pub fn face(cover: Option<&ImageSource>, name: &str, size: Pixels, corner: Pixels, tokens: &Tokens) -> Div {
    let place = div().size(size).flex_none().rounded(corner).overflow_hidden();
    match cover {
        Some(cover) => place.child(Picture::source(cover).rounded(corner).focus(0.5, 0.1)),
        None => place
            .flex()
            .items_center()
            .justify_center()
            .bg(tokens.placeholder())
            .text_size(size * 0.34)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(tokens.fg2)
            .child(cover_initials(name)),
    }
}

/// The outfits of a character to choose from, after the choice to change nothing.
pub fn outfits(
    performer: &Performer,
    chosen: Option<i64>,
    disabled: bool,
    pick: impl Fn(Option<i64>, &mut Window, &mut App) + Clone + 'static,
) -> Div {
    let none = (None, t!("desktop.spf.skins.none"));
    let all = std::iter::once(none).chain(performer.outfits.iter().map(|outfit| (Some(outfit.id), outfit.name.clone())));
    chips().children(all.map(|(id, name)| {
        let pick = pick.clone();
        Chip::new(("outfit", id.unwrap_or_default() as u64), name)
            .selected(chosen == id)
            .disabled(disabled)
            .on_click(move |_, window, cx| pick(id, window, cx))
    }))
}
