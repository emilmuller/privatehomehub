//! A chat goes on behind what floats over it, as in macOS: the tools of its page above, and below the field for the next
//! message. All of it can still be scrolled to where nothing is in front of it.
//!
//! [`floats_below`] puts something in front of the end of a page. What the page has in it can go on behind that, like
//! [`Messages`], or stay above it, see [`stays_above`].

use gpui_kit::component::message_scroller::{MessageScroller, MessageScrollerState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, Element, ElementId, Entity, GlobalElementId, InspectorElementId, LayoutId,
    Pixels, Size, Style as Layout, StyleRefinement, Window, fill, linear_color_stop, linear_gradient, point, px,
    relative, size,
};

use crate::{
    ActiveStyle,
    frame::{goes_behind, tools_veil},
    scroll::within,
};

/// Between the first or the last message and what floats there.
const AROUND: Pixels = px(10.);

/// Said to a page: how much of it is behind something at its lower end.
#[derive(Clone, Copy, PartialEq, Default)]
pub struct Below(Pixels);

/// How much of a page is behind what floats in front of its lower end.
pub fn height_below(window: &Window) -> Pixels {
    window.surroundings::<Below>().map_or(px(0.), |below| below.0)
}

/// Something that is as large as there is room.
fn fills(window: &mut Window, cx: &mut App) -> LayoutId {
    let whole = Layout { size: size(relative(1.).into(), relative(1.).into()), ..Layout::default() };
    window.request_layout(whole, [], cx)
}

fn definite(size: Size<Pixels>) -> Size<AvailableSpace> {
    size.map(AvailableSpace::Definite)
}

/// `page`, with `front` in front of its lower end.
pub fn floats_below(page: impl IntoElement, front: impl IntoElement) -> Floats {
    Floats { page: page.into_any_element(), front: front.into_any_element() }
}

pub struct Floats {
    page: AnyElement,
    front: AnyElement,
}

/// Something in a page that has no use for what is behind the field, and ends above it.
pub fn stays_above(content: impl IntoElement) -> Above {
    Above(content.into_any_element())
}

pub struct Above(AnyElement);

/// The messages of `scroller`. `jump` is how the button looks that leads back down to the last ones.
pub fn messages(
    id: impl Into<ElementId>,
    scroller: &Entity<MessageScrollerState>,
    messages: MessageScroller,
    jump: StyleRefinement,
) -> Messages {
    Messages { id: id.into(), scroller: scroller.clone(), messages: Some(messages), jump, shown: None }
}

pub struct Messages {
    id: ElementId,
    scroller: Entity<MessageScrollerState>,
    messages: Option<MessageScroller>,
    jump: StyleRefinement,
    shown: Option<AnyElement>,
}

/// How much of the messages is behind something. It is said to them, see [`in_front_of`].
#[derive(Clone, Copy, PartialEq, Default)]
pub struct Behind {
    above: Pixels,
    below: Pixels,
}

/// How much is in front of the messages that this is one of: above, and below.
pub(crate) fn in_front_of(window: &Window) -> (Pixels, Pixels) {
    let behind = window.surroundings::<Behind>().copied().unwrap_or_default();
    (behind.above, behind.below)
}

impl Element for Floats {
    type RequestLayoutState = ();
    /// What is said to the page.
    type PrepaintState = Below;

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
        (fills(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Below {
        // It can be in front of a page that has something in front of it already.
        let before = height_below(window);
        let room = size(AvailableSpace::Definite(bounds.size.width), AvailableSpace::MinContent);
        let height = self.front.layout_as_root(room, window, cx).height;
        let below = Below(before + height);
        window.with_surroundings(below, |window| {
            self.page.layout_as_root(definite(bounds.size), window, cx);
            self.page.prepaint_at(bounds.origin, window, cx);
        });
        self.front.prepaint_at(point(bounds.left(), bounds.bottom() - before - height), window, cx);
        below
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        below: &mut Below,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_surroundings(*below, |window| self.page.paint(window, cx));
        self.front.paint(window, cx);
    }
}

impl Element for Above {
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
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (fills(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let height = (bounds.size.height - height_below(window)).max(px(0.));
        self.0.layout_as_root(definite(size(bounds.size.width, height)), window, cx);
        self.0.prepaint_at(bounds.origin, window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.0.paint(window, cx);
    }
}

impl Element for Messages {
    type RequestLayoutState = ();
    type PrepaintState = Behind;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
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
        (fills(window, cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Behind {
        let above = goes_behind(bounds, window, cx).unwrap_or_default();
        let behind = Behind { above, below: height_below(window) };
        let before = id.and_then(|id| window.with_element_state(id, |known: Option<Behind>, _| (known, behind)));
        if let Some(before) = before {
            window.moves_end_of_list(behind.below - before.below);
        }
        if before != Some(behind) {
            // The first and the last message make room for it, and they were measured without.
            self.scroller.update(cx, |scroller, cx| {
                // Whoever sees the last message still does when what is in front of it gets higher.
                if before.is_some() && !scroller.is_scrolled_up() {
                    scroller.scroll_to_end(cx);
                }
                let count = scroller.item_count();
                if count > 0 {
                    scroller.remeasure_items(0..1, cx);
                    scroller.remeasure_items(count - 1..count, cx);
                }
            });
        }
        let whole = Bounds::from_corners(bounds.origin - point(px(0.), above), bounds.bottom_right());
        self.shown = self.messages.take().map(|messages| {
            let room = StyleRefinement::default().pt(above + AROUND).pb(behind.below + AROUND);
            let jump = self.jump.clone().mb(behind.below);
            let mut shown = messages.with_list_style(room).with_jump_button_style(jump).size_full().into_any_element();
            window.with_surroundings(behind, |window| {
                shown.layout_as_root(definite(whole.size), window, cx);
                within(window, |window| shown.prepaint_at(whole.origin, window, cx));
            });
            shown
        });
        behind
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        Behind { above, below }: &mut Behind,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(shown) = &mut self.shown {
            window.with_surroundings(Behind { above: *above, below: *below }, |window| shown.paint(window, cx));
        }
        if *above > px(0.) {
            let top = self.scroller.read(cx).logical_scroll_top();
            // After a few pixels it is all there, so it doesn't matter how long the first message is.
            let gone = if top.item_ix > 0 { *above } else { top.offset_in_item };
            let tools = Bounds::new(bounds.origin - point(px(0.), *above), size(bounds.size.width, *above));
            tools_veil(tools, gone, window, cx);
        }
        if *below > px(0.) {
            // Words that go by behind the field don't mix with those in it. With words above the field as well, nothing of
            // the messages is seen there.
            let (full, most) = if *below > px(80.) { (px(20.) / *below, 1.) } else { (0.8, 0.92) };
            let page = cx.style().colors.pane;
            let under = Bounds::from_corners(point(bounds.left(), bounds.bottom() - *below), bounds.bottom_right());
            let (start, end) = (linear_color_stop(page.opacity(0.), 0.), linear_color_stop(page.opacity(most), full));
            window.paint_quad(fill(under, linear_gradient(180., start, end)));
        }
    }
}
