//! A button with a menu or another action beside it, in one shape.

use std::rc::Rc;

use gpui_kit::{
    App, ClickEvent, ElementId, FontWeight, InteractiveElement, IntoElement, ParentElement, Pixels, RenderOnce, Role,
    SharedString, StatefulInteractiveElement, Styled, Window, base::TestSupportExt, black, component::spinner::Spinner,
    div, prelude::FluentBuilder, px, white,
};

use crate::{
    focus::{Focusable, focus_handle, focus_ring, part},
    icon::{Lucide, icon},
    label::tooltip,
    menu::Menu,
    overlay::popup::{Content, MenuBuilder, PopupTrigger},
    theme::{ThemeExt, text},
};

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

enum Secondary {
    Menu(MenuBuilder),
    Action(Lucide, ClickHandler),
}

const HEIGHT: Pixels = px(38.);
const CORNER: Pixels = px(12.);

/// The page's main action with the other ways to do it. One half may be off while the other works.
///
/// ```ignore
/// SplitButton::new("launch", "启动").icon(Lucide::Play).on_click(start).menu("更多启动方式", more)
/// ```
#[derive(IntoElement)]
pub struct SplitButton {
    id: ElementId,
    label: SharedString,
    icon: Option<Lucide>,
    disabled: bool,
    loading: bool,
    tooltip: Option<SharedString>,
    on_click: Option<ClickHandler>,
    secondary: Option<(SharedString, Secondary)>,
}

impl SplitButton {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            disabled: false,
            loading: false,
            tooltip: None,
            on_click: None,
            secondary: None,
        }
    }
    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }
    /// Turns the main half off. The menu stays usable.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    /// Shows that the main action is running and ignores clicks on it.
    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }
    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }
    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
    /// The menu, and what it is called.
    pub fn menu(
        mut self,
        label: impl Into<SharedString>,
        build: impl Fn(&mut Window, &mut App) -> Menu + 'static,
    ) -> Self {
        self.secondary = Some((label.into(), Secondary::Menu(Rc::new(build))));
        self
    }
    /// A single action in place of the menu.
    pub fn action(
        mut self,
        label: impl Into<SharedString>,
        icon: Lucide,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.secondary = Some((label.into(), Secondary::Action(icon, Rc::new(handler))));
        self
    }
}

impl RenderOnce for SplitButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = cx.tokens().clone();
        let color = tokens.accent_fg;
        let inactive = self.disabled || self.loading;
        let focus = focus_handle(&self.id, window, cx);
        let more_id = part(&self.id, "more");
        let more_focus = focus_handle(&more_id, window, cx);
        let whole = self.secondary.is_none();
        div()
            .relative()
            .h(HEIGHT)
            .flex()
            .flex_none()
            .items_center()
            .rounded(CORNER)
            .bg(tokens.accent_fill())
            .shadow(tokens.glow())
            .text_color(color)
            .child(
                div()
                    .id(self.id)
                    .test_support()
                    .role(Role::Button)
                    .aria_label(self.label.clone())
                    .relative()
                    .h_full()
                    .pl(px(15.))
                    .pr(px(if whole { 15. } else { 13. }))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded_l(CORNER)
                    .when(whole, |half| half.rounded_r(CORNER))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(text::BODY)
                    .whitespace_nowrap()
                    .when(self.disabled, |half| half.opacity(0.6))
                    .when(!inactive, |half| {
                        half.control(&focus)
                            .cursor_pointer()
                            .hover(|style| style.bg(white().opacity(0.14)))
                            .active(|style| style.bg(black().opacity(0.1)))
                            .when_some(self.on_click, |half, handler| {
                                half.on_click(move |event, window, cx| handler(event, window, cx))
                            })
                    })
                    .when_some(self.tooltip, |half, text| half.tooltip(tooltip(text)))
                    .map(|half| match self.loading {
                        true => half.child(Spinner::new().color(color)),
                        false => half.children(self.icon.map(|name| icon(name, px(16.), color))),
                    })
                    .child(self.label)
                    .child(focus_ring(&focus, CORNER, &tokens)),
            )
            .when_some(self.secondary, |button, (label, secondary)| {
                let trigger = PopupTrigger::of(&more_id, window, cx).align_end(true);
                let (symbol, handler) = match secondary {
                    Secondary::Menu(build) => {
                        trigger.content(Content::Menu(build));
                        (Lucide::ChevronDown, None)
                    }
                    Secondary::Action(symbol, handler) => {
                        if trigger.is_open() {
                            let menu = trigger.clone();
                            window.defer(cx, move |window, cx| {
                                if menu.is_open() {
                                    menu.toggle(window, cx);
                                }
                            });
                        }
                        (symbol, Some(handler))
                    }
                };
                let open = handler.is_none() && trigger.is_open();
                let place = trigger.measure();
                button.child(div().w(px(1.)).h(px(18.)).bg(color.opacity(0.24))).child(
                    div()
                        .id(more_id)
                        .test_support()
                        .role(Role::Button)
                        .aria_label(label.clone())
                        .relative()
                        .h_full()
                        .w(px(34.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_r(CORNER)
                        .control(&more_focus)
                        .cursor_pointer()
                        .when(open, |half| half.bg(black().opacity(0.1)))
                        .hover(|style| style.bg(white().opacity(0.14)))
                        .on_click(move |event, window, cx| {
                            cx.stop_propagation();
                            match &handler {
                                Some(click) => click(event, window, cx),
                                None => trigger.toggle(window, cx),
                            }
                        })
                        .when(!open, |half| half.tooltip(tooltip(label)))
                        .child(icon(symbol, px(16.), color))
                        .child(place)
                        .child(focus_ring(&more_focus, CORNER, &tokens)),
                )
            })
    }
}
