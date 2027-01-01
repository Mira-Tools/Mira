//! Parts that take another form where there is less room.

use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, ParentElement, Pixels, Style, Styled, Window, div, point, px, relative, size,
};

/// The middle of a bar: something on the left that has several forms, and something on the right
/// whose width gives way first. Shows the first form that fits.
///
/// ```ignore
/// FitRow::new(search, px(150.)..px(200.)).form(wide).form(narrow)
/// ```
pub struct FitRow {
    forms: Vec<AnyElement>,
    end: AnyElement,
    end_width: std::ops::Range<Pixels>,
    height: Pixels,
    gap: Pixels,
}

impl FitRow {
    /// `end_width` is from the least to the preferred width of `end`.
    pub fn new(end: impl IntoElement, end_width: std::ops::Range<Pixels>) -> Self {
        Self {
            forms: Vec::new(),
            end: div().w_full().child(end).into_any_element(),
            end_width,
            height: crate::theme::height::CONTROL,
            gap: px(10.),
        }
    }
    /// Adds a form, narrower than the ones before. The last one is shown however little room there is.
    pub fn form(mut self, form: impl IntoElement) -> Self {
        self.forms.push(form.into_any_element());
        self
    }
}

/// Which of the forms to show, and how wide the end becomes.
fn choose(widths: &[Pixels], room: Pixels, end: &std::ops::Range<Pixels>, gap: Pixels) -> (Option<usize>, Pixels) {
    let left = |width: Pixels| room - width - gap;
    let fitting = widths.iter().position(|width| left(*width) >= end.start);
    let index = fitting.or(widths.len().checked_sub(1));
    let free = index.map_or(room, |index| left(widths[index]));
    (index, free.min(end.end).max(px(0.)))
}

impl Element for FitRow {
    type RequestLayoutState = ();
    /// The form that is shown.
    type PrepaintState = Option<usize>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.height = self.height.into();
        style.flex_grow = 1.;
        style.flex_shrink = 1.;
        style.flex_basis = relative(0.).into();
        style.min_size.width = px(0.).into();
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<usize> {
        let free = size(AvailableSpace::MaxContent, AvailableSpace::MinContent);
        let sizes: Vec<_> = self.forms.iter_mut().map(|form| form.layout_as_root(free, window, cx)).collect();
        let widths: Vec<_> = sizes.iter().map(|size| size.width).collect();
        let (index, width) = choose(&widths, bounds.size.width, &self.end_width, self.gap);
        let centered = |height: Pixels| bounds.origin.y + (bounds.size.height - height) / 2.;
        if let Some(index) = index {
            self.forms[index].prepaint_at(point(bounds.origin.x, centered(sizes[index].height)), window, cx);
        }
        let end = self.end.layout_as_root(size(width.into(), AvailableSpace::MinContent), window, cx);
        self.end.prepaint_at(point(bounds.right() - width, centered(end.height)), window, cx);
        index
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        index: &mut Option<usize>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(form) = index.and_then(|index| self.forms.get_mut(index)) {
            form.paint(window, cx);
        }
        self.end.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_form_that_leaves_the_end_its_least_width_is_shown() {
        let widths = [px(300.), px(240.), px(80.)];
        let end = px(150.)..px(200.);
        let shown = |room: f32| choose(&widths, px(room), &end, px(10.));
        assert_eq!(shown(600.), (Some(0), px(200.)));
        assert_eq!(shown(470.), (Some(0), px(160.)));
        assert_eq!(shown(459.), (Some(1), px(200.)));
        assert_eq!(shown(399.), (Some(2), px(200.)));
        // The last form stays and the end takes what is left.
        assert_eq!(shown(200.), (Some(2), px(110.)));
        assert_eq!(shown(50.), (Some(2), px(0.)));
        assert_eq!(choose(&[], px(300.), &end, px(10.)), (None, px(200.)));
    }
}
