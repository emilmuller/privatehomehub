//! Text that is no wider than the longest of its lines.
//!
//! Text that wraps takes all the room it gets, even if every line ends well before the edge. In a bubble that leaves an empty
//! strip on the right, which looks like a mistake. As in Messages on a Mac, a bubble ends where its text ends.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, LayoutId, Pixels,
    SharedString, Style, Window, WrappedLine, px, size,
};

/// Lays out `child`, which shows only `text`, in the room that its longest line needs. The lines wrap at `room`, or before
/// that if there is less.
pub fn hug(text: impl Into<SharedString>, room: Pixels, child: impl IntoElement) -> impl IntoElement {
    Hug { text: text.into(), room, child: child.into_any_element() }
}

struct Hug {
    text: SharedString,
    room: Pixels,
    child: AnyElement,
}

impl Element for Hug {
    type RequestLayoutState = ();
    type PrepaintState = ();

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
        _: &mut App,
    ) -> (LayoutId, ()) {
        let (text, room) = (self.text.clone(), self.room);
        let style = window.text_style();
        let letters = style.font_size.to_pixels(window.rem_size());
        let line_height = window.line_height();
        let run = style.to_run(text.len());
        let layout = window.request_measured_layout(Style::default(), move |known, available, window, _| {
            let given = known.width.or(match available.width {
                AvailableSpace::Definite(width) => Some(width),
                _ => None,
            });
            let wraps_at = given.map_or(room, |given| given.min(room));
            let runs = std::slice::from_ref(&run);
            let lines = window.text_system().shape_text(text.clone(), letters, runs, Some(wraps_at), None);
            let lines = lines.unwrap_or_default();
            let longest = lines.iter().map(longest).fold(px(0.), Pixels::max);
            let height = lines.iter().map(|line| line.size(line_height).height).fold(px(0.), |all, one| all + one);
            // A little more, or rounding could make the longest line wrap.
            size(known.width.unwrap_or((longest + px(1.)).ceil().min(wraps_at)), height)
        });
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint_as_root(bounds.origin, bounds.size.map(AvailableSpace::Definite), window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

/// How wide the longest part of a line is after it was wrapped. The space at its end counts, because it needs room there too.
fn longest(line: &WrappedLine) -> Pixels {
    let mut from = px(0.);
    let mut longest = px(0.);
    for boundary in line.wrap_boundaries() {
        let at = line.runs()[boundary.run_ix].glyphs[boundary.glyph_ix].position.x;
        longest = longest.max(at - from);
        from = at;
    }
    longest.max(line.unwrapped_layout.width - from)
}
