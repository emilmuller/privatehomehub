//! What is longer than its place scrolls, with a bar that shows where you are and how much there is.
//!
//! Everything that scrolls uses [`Scrolls`] or [`with_bar`] and nothing else, so that no place is without its bar.

use std::time::{Duration, Instant};

use gpui_kit::accesskit::{Node, Role};
use gpui_kit::base::{
    Scrollbar, ScrollbarAxis, ScrollbarHandle, ScrollbarMode, ScrollbarMotion, ScrollbarStyles, ScrollbarTheme,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    A11ySubtreeBuilder, AbsoluteLength, AnyElement, App, Bounds, Div, ElementId, Global, GlobalElementId,
    InspectorElementId, Interactivity, LayoutId, Pixels, ScrollHandle, SharedString, StyleRefinement, Window, canvas,
    div, point, px, size,
};

use crate::Colors;
use crate::motion::OPEN;

/// The strip at the edge that the bar has for itself.
const STRIP: Pixels = px(12.);
/// From the edge to the bar.
const INSET: Pixels = px(2.);
const THIN: Pixels = px(5.);
/// Under the pointer, there is something to take hold of.
const WIDE: Pixels = px(8.);
/// However long a list is, its bar can still be caught.
const SHORTEST: Pixels = px(36.);

/// How the bars look, here and in the parts of the kit that have their own, such as long text fields and chats. It's always
/// there where there is more to see: whoever doesn't know that something goes on below never looks.
pub(crate) fn bars(colors: &Colors) -> ScrollbarTheme {
    let (rest, near) = (colors.text_disabled, colors.text_tertiary);
    let styles = ScrollbarStyles::default()
        .track(|track| track.bg(gpui_kit::transparent_black()).width(STRIP))
        .thumb(|thumb| thumb.bg(rest).width(THIN).inset(INSET).radius(THIN / 2.).min_length(SHORTEST))
        .thumb_hover(|thumb| thumb.bg(near).width(WIDE).radius(WIDE / 2.))
        .thumb_active(|thumb| thumb.bg(near).width(WIDE).radius(WIDE / 2.));
    ScrollbarTheme::new()
        .with_mode(ScrollbarMode::Always)
        .with_motion(ScrollbarMotion::default().with_expand(OPEN))
        .with_styles(styles)
}

/// For a box that is smaller than what is in it.
pub trait Scrolls: StatefulInteractiveElement + Element {
    fn scrolls(self) -> Scrolling<Self> {
        Scrolling::new(self.overflow_y_scroll(), ScrollbarAxis::Vertical)
    }

    fn scrolls_sideways(self) -> Scrolling<Self> {
        Scrolling::new(self.overflow_x_scroll(), ScrollbarAxis::Horizontal)
    }

    fn scrolls_both_ways(self) -> Scrolling<Self> {
        Scrolling::new(self.overflow_scroll(), ScrollbarAxis::Both)
    }
}

impl<E: StatefulInteractiveElement + Element> Scrolls for E {}

/// For a list that only draws the rows in sight and keeps by itself where it is. It fills the box that comes back.
pub fn with_bar(list: impl IntoElement, handle: &(impl ScrollbarHandle + Clone)) -> Div {
    // Without a place of its own it would come after the list, where nobody sees it.
    let bar = div().absolute().inset_0().child(Scrollbar::vertical(handle).viewport_from_layout());
    div().relative().size_full().child(list).child(bar)
}

/// The part of a page that somebody looks for by its name.
struct Wanted {
    name: SharedString,
    /// Since when a page shows it.
    since: Option<Instant>,
    /// Where it is, until the box around it has moved there.
    top: Option<Pixels>,
}

impl Global for Wanted {}

/// What is above it can still arrive for this long, and would push it out of view again.
const SETTLING: Duration = Duration::from_millis(600);
/// Between the top of the box and what it scrolls to.
const ABOVE: Pixels = px(12.);

/// Scrolls to the [`place`] with this name as soon as a page shows it.
pub fn scroll_to_place(name: impl Into<SharedString>, cx: &mut App) {
    cx.set_global(Wanted { name: name.into(), since: None, top: None });
    cx.refresh_windows();
}

/// Marks where something begins that people look for by its name. Goes into a box that is `relative`, and takes no room.
pub fn place(name: SharedString) -> impl IntoElement {
    let look = move |bounds: Bounds<Pixels>, _: &mut Window, cx: &mut App| {
        if cx.try_global::<Wanted>().is_some_and(|wanted| wanted.name == name) {
            let wanted = cx.global_mut::<Wanted>();
            wanted.since.get_or_insert_with(Instant::now);
            wanted.top = Some(bounds.top());
        }
    };
    canvas(look, |_, _, _, _| {}).absolute().top_0().left_0().size_0()
}

/// Moves a box to what is wanted, if that is in it.
fn follow(handle: &ScrollHandle, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    if cx.try_global::<Wanted>().is_none_or(|wanted| wanted.top.is_none()) {
        return;
    }
    let wanted = cx.global_mut::<Wanted>();
    let Some(top) = wanted.top.take() else { return };
    if wanted.since.is_some_and(|since| since.elapsed() > SETTLING) {
        cx.remove_global::<Wanted>();
        return;
    }
    let mut offset = handle.offset();
    offset.y = (offset.y - (top - bounds.top() - ABOVE)).clamp(-handle.max_offset().y, px(0.));
    if offset != handle.offset() {
        handle.set_offset(offset);
    }
    window.request_animation_frame();
}

/// The box itself, with its bar on top. The bar takes no room and nothing around the box notices it.
pub struct Scrolling<E> {
    /// Only gone for the moment in which the box is told what follows its way.
    inside: Option<E>,
    handle: Option<ScrollHandle>,
    axis: ScrollbarAxis,
    has_bar: bool,
}

impl<E: StatefulInteractiveElement + Element> Scrolling<E> {
    fn new(inside: E, axis: ScrollbarAxis) -> Self {
        Self { inside: Some(inside), handle: None, axis, has_bar: true }
    }

    /// Without one, something else has to show where it is, such as the years beside all photos.
    pub fn bar(mut self, has_bar: bool) -> Self {
        self.has_bar = has_bar;
        self
    }

    /// Whoever wants to know how far it is, or to move it. Otherwise it keeps that for itself.
    pub fn track_scroll(mut self, handle: &ScrollHandle) -> Self {
        self.handle = Some(handle.clone());
        self
    }

    fn inside(&self) -> &E {
        self.inside.as_ref().expect("the box is only taken out for a moment")
    }

    fn inside_mut(&mut self) -> &mut E {
        self.inside.as_mut().expect("the box is only taken out for a moment")
    }
}

impl<E: StatefulInteractiveElement + Element> Styled for Scrolling<E> {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.interactivity().base_style
    }
}

impl<E: StatefulInteractiveElement + Element> InteractiveElement for Scrolling<E> {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.inside_mut().interactivity()
    }
}

impl<E: StatefulInteractiveElement + Element> StatefulInteractiveElement for Scrolling<E> {}

impl<E: StatefulInteractiveElement + Element + ParentElement> ParentElement for Scrolling<E> {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.inside_mut().extend(elements);
    }
}

impl<E: StatefulInteractiveElement + Element> Element for Scrolling<E> {
    type RequestLayoutState = (E::RequestLayoutState, ScrollHandle);
    type PrepaintState = (E::PrepaintState, Option<AnyElement>);

    fn id(&self) -> Option<ElementId> {
        self.inside().id()
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.inside().source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let known = |known: Option<ScrollHandle>, _: &mut Window| {
            let known = known.unwrap_or_default();
            (known.clone(), known)
        };
        let handle = match (&self.handle, id) {
            (Some(handle), _) => handle.clone(),
            (None, Some(id)) => window.with_element_state(id, known),
            (None, None) => ScrollHandle::new(),
        };
        self.inside = self.inside.take().map(|inside| inside.track_scroll(&handle));
        let (layout, state) = self.inside_mut().request_layout(id, inspector, window, cx);
        (layout, (state, handle))
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (state, handle): &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let inside = self.inside_mut().prepaint(id, inspector, bounds, state, window, cx);
        if self.axis != ScrollbarAxis::Horizontal {
            follow(handle, bounds, window, cx);
        }
        // Only now it's known how much there is, and how far the box goes. The bar stays out of round corners.
        let corners = &self.inside_mut().interactivity().base_style.corner_radii;
        let clear = |corner: Option<AbsoluteLength>| corner.map_or(px(0.), |it| it.to_pixels(window.rem_size()) * 0.6);
        let (above, below) = (clear(corners.top_right), clear(corners.bottom_right));
        let bar = self.has_bar.then(|| {
            let mut bar = Scrollbar::new(handle).axis(self.axis).into_any_element();
            let room = size(bounds.size.width, (bounds.size.height - above - below).max(px(0.)));
            bar.prepaint_as_root(bounds.origin + point(px(0.), above), room.into(), window, cx);
            bar
        });
        (inside, bar)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (state, _): &mut Self::RequestLayoutState,
        (inside, bar): &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inside_mut().paint(id, inspector, bounds, state, inside, window, cx);
        if let Some(bar) = bar {
            bar.paint(window, cx);
        }
    }

    fn a11y_role(&self) -> Option<Role> {
        self.inside().a11y_role()
    }

    fn write_a11y_info(&self, node: &mut Node) {
        self.inside().write_a11y_info(node);
    }

    fn a11y_synthetic_children(&mut self, (inside, _): &mut Self::PrepaintState, builder: &mut A11ySubtreeBuilder) {
        self.inside_mut().a11y_synthetic_children(inside, builder);
    }
}
