//! A movement that plays in the game: its name, what can be done with it and where it is.

use qaqr_core::view::works::clock;
use qaqr_ui::prelude::*;

/// `controls` stand beside the name. The place in it is told when the handle is let go.
pub fn player(
    name: impl Into<SharedString>,
    (time, length): (f64, f64),
    controls: impl IntoIterator<Item = AnyElement>,
    on_seek: impl Fn(&f64, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    let tokens = cx.tokens();
    let length = length.max(0.1);
    let place = Slider::new("motion-place", time.clamp(0., length))
        .range(0., length)
        .step(0.1)
        .plain()
        .format(clock)
        .on_commit(on_seek);
    div()
        .py(px(10.))
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(name.into()))
                .children(controls),
        )
        .child(
            div().flex().items_center().gap(px(12.)).child(div().flex_1().child(place)).child(
                div().text_size(text::SMALL).text_color(tokens.fg3).child(format!("{} / {}", clock(time), clock(length))),
            ),
        )
}
