//! What is longer than its place scrolls, with a bar that shows where you are and how much there is. As on a Mac, the bar
//! of a page shows for a moment when the page opens, while something scrolls, and under the pointer.
//!
//! A box in a page, such as what a step of the assistant printed, always shows its bar while there is more in it. Nobody
//! expects that something in the middle of a page goes on, and its last line can look like its end.
//!
//! The wheel moves one thing at a time, see `one_scrolls.rs` in `vendor/gpui-fast`.
//!
//! Everything that scrolls uses [`Scrolls`] or [`with_bar`] and nothing else, so that no place is without its bar.

use std::{panic::Location, time::Duration};

use gpui_kit::accesskit::{Node, Role};
use gpui_kit::base::{
    Scrollbar, ScrollbarAxis, ScrollbarHandle, ScrollbarMode, ScrollbarMotion, ScrollbarStyles, ScrollbarTheme,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    A11ySubtreeBuilder, AbsoluteLength, AnyElement, App, AsyncApp, Bounds, Context, Div, ElementId, Entity, Global,
    GlobalElementId, InspectorElementId, Interactivity, LayoutId, Pixels, ScrollHandle, SharedString, Size,
    StyleRefinement, WeakEntity, Window, canvas, div, fill, point, px, size,
};
use web_time::Instant;

use crate::{
    ActiveStyle, Colors,
    ambience::Light,
    frame::{Says, clear_of_frame, goes_behind, scroll_edge, tools_veil},
};

/// The strip at the edge that the bar has for itself.
const STRIP: Pixels = px(12.);
/// From the edge to the bar.
const INSET: Pixels = px(2.);
const THIN: Pixels = px(5.);
/// Under the pointer, there is something to take hold of.
const WIDE: Pixels = px(8.);
/// However long a list is, its bar can still be caught.
const SHORTEST: Pixels = px(36.);

/// How long a bar shows when its page opens, so that everybody sees that something goes on below.
const GREETING: Duration = Duration::from_millis(1500);
/// How long it stays after the last movement.
const IDLE: Duration = Duration::from_millis(1100);
const FADE: Duration = Duration::from_millis(260);
/// It is there, or as wide as under the pointer.
const COMES: Duration = Duration::from_millis(120);

/// Said to everything that is in something that scrolls.
#[derive(Clone, PartialEq)]
struct Within;

/// Lays out what is in something that scrolls, so that the boxes in there know it.
pub(crate) fn within<R>(window: &mut Window, prepaint: impl FnOnce(&mut Window) -> R) -> R {
    window.with_surroundings(Within, prepaint)
}

/// How the bars look, here and in the parts of the kit that have their own, such as long text fields and chats.
pub(crate) fn bars(colors: &Colors) -> ScrollbarTheme {
    let (rest, near) = (colors.text_disabled, colors.text_tertiary);
    let styles = ScrollbarStyles::default()
        .track(|track| track.bg(gpui_kit::transparent_black()).width(STRIP))
        .thumb(|thumb| thumb.bg(rest).width(THIN).inset(INSET).radius(THIN / 2.).min_length(SHORTEST))
        .thumb_hover(|thumb| thumb.bg(near).width(WIDE).radius(WIDE / 2.))
        .thumb_active(|thumb| thumb.bg(near).width(WIDE).radius(WIDE / 2.));
    ScrollbarTheme::new()
        .with_mode(ScrollbarMode::Hover)
        .with_motion(ScrollbarMotion::default().with_expand(COMES).with_enter(COMES).with_exit(FADE).with_idle(IDLE))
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
#[track_caller]
pub fn with_bar(list: impl IntoElement, handle: &(impl ScrollbarHandle + Clone)) -> Div {
    let (handle, its) = (handle.clone(), handle.clone());
    // Several lists of one page each keep a bar of their own.
    let name = ElementId::CodeLocation(*Location::caller());
    let same = name.clone();
    let place = move |at, window: &mut Window, cx: &mut App| {
        window.with_id(name, |window| bar(&its, ScrollbarAxis::Vertical, at, window, cx))
    };
    let paint = move |_, mut bar: AnyElement, window: &mut Window, cx: &mut App| {
        window.with_id(same, |window| bar.paint(window, cx));
    };
    // Without a place of its own it would come after the list, where nobody sees it.
    let bar = canvas(place, paint).absolute().inset_0();
    let edge = move |at, (), window: &mut Window, cx: &mut App| scroll_edge(at, -handle.offset().y, window, cx);
    let edge = canvas(|_, _, _| {}, edge).absolute().inset_0();
    let list = Says(Within, list.into_any_element());
    div().relative().size_full().child(list).child(edge).child(bar)
}

/// The bar of a box, laid out and ready to paint. It stays out of the round corners of the window and away from its tools.
fn bar<H: ScrollbarHandle + Clone>(
    handle: &H,
    axis: ScrollbarAxis,
    at: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let room = clear_of_frame(at, window, cx);
    // It can be shorter than the box, and still gets to its end together with it.
    let whole = room.size + handle.content_size() - handle.viewport_bounds().size;
    let stays = window.surroundings::<Within>().is_some();
    let now = Bar { handle: handle.clone(), axis, room, whole, greets: true, stays };
    let known = |known: Option<Entity<Bar<H>>>, _: &mut Window| {
        let bar = match known {
            Some(bar) => {
                bar.aside(cx, |bar, cx| bar.goes_with(now, cx));
                bar
            }
            None => cx.new(|cx| now.greet(cx)),
        };
        (bar.clone(), bar)
    };
    let bar = window.with_global_id("bar".into(), |id, window| window.with_element_state(id, known));
    // The box around it is what lets it be drawn again without the page. The outermost part of something that is laid out
    // on its own can't be.
    let bar = div().size_full().child(bar.cached(StyleRefinement::default().size_full()));
    let mut bar = bar.into_any_element();
    bar.prepaint_as_root(room.origin, room.size.into(), window, cx);
    bar
}

/// The bar is a view of its own. When it fades, gets wider under the pointer or is dragged, only the bar is drawn again,
/// and not the page that it belongs to.
struct Bar<H> {
    handle: H,
    axis: ScrollbarAxis,
    room: Bounds<Pixels>,
    whole: Size<Pixels>,
    /// Whether its page has just opened.
    greets: bool,
    /// Whether it's in something else that scrolls, and always shows.
    stays: bool,
}

impl<H: ScrollbarHandle + Clone> Bar<H> {
    fn greet(self, cx: &mut Context<Self>) -> Self {
        let done = async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            cx.background_executor().timer(GREETING).await;
            let done = |this: &mut Self, cx: &mut Context<Self>| {
                this.greets = false;
                cx.notify();
            };
            this.update(cx, done).ok();
        };
        cx.spawn(done).detach();
        self
    }

    /// It can have another box now, or another place.
    fn goes_with(&mut self, now: Self, cx: &mut Context<Self>) {
        if (self.axis, self.room, self.whole, self.stays) != (now.axis, now.room, now.whole, now.stays) {
            cx.notify();
        }
        *self = Self { greets: self.greets, ..now };
    }
}

impl<H: ScrollbarHandle + Clone> Render for Bar<H> {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mode = if self.greets || self.stays { ScrollbarMode::Always } else { ScrollbarMode::Hover };
        Scrollbar::new(&self.handle).axis(self.axis).mode(mode).viewport_bounds(self.room).scroll_size(self.whole)
    }
}

/// The part of a page that somebody looks for by its name.
struct Wanted {
    name: SharedString,
    lights_up: bool,
    /// Since when a page shows it.
    since: Option<Instant>,
    /// Where it is, until the box around it has moved there.
    top: Option<Pixels>,
}

impl Global for Wanted {}

/// The part that somebody just went to lights up for a moment, so that nobody has to look for it again on the page.
struct Lit {
    name: SharedString,
    since: Instant,
}

impl Global for Lit {}

const LIT: Duration = Duration::from_millis(1600);
/// How far the light goes beyond the words.
const AROUND: Pixels = px(8.);

/// What is above it can still arrive for this long, and would push it out of view again.
const SETTLING: Duration = Duration::from_millis(600);
/// Between the top of the box and what it scrolls to.
const ABOVE: Pixels = px(12.);

/// Scrolls to the [`place`] with this name as soon as a page shows it.
pub fn scroll_to_place(name: impl Into<SharedString>, cx: &mut App) {
    cx.set_global(Wanted { name: name.into(), lights_up: true, since: None, top: None });
    cx.draw_changed();
}

/// The same for what somebody just opened there. They look at it already, so it does not light up.
pub fn scroll_to_opened(name: impl Into<SharedString>, cx: &mut App) {
    cx.set_global(Wanted { name: name.into(), lights_up: false, since: None, top: None });
    cx.draw_changed();
}

/// Marks something that people look for by its name, and lights up when they go there. Goes into a box that is `relative`,
/// and takes no room.
pub fn place(name: SharedString) -> impl IntoElement {
    let lights = name.clone();
    let look = move |bounds: Bounds<Pixels>, _: &mut Window, cx: &mut App| {
        if cx.try_global::<Wanted>().is_some_and(|wanted| wanted.name == name) {
            let wanted = cx.global_mut::<Wanted>();
            wanted.top = Some(bounds.top());
            if wanted.since.is_none() {
                wanted.since = Some(Instant::now());
                if wanted.lights_up {
                    cx.set_global(Lit { name: name.clone(), since: Instant::now() });
                }
            }
        }
    };
    let light = move |bounds: Bounds<Pixels>, (), window: &mut Window, cx: &mut App| {
        let Some(lit) = cx.try_global::<Lit>().filter(|lit| lit.name == lights) else { return };
        let gone = lit.since.elapsed().as_secs_f32() / LIT.as_secs_f32();
        if gone < 1. {
            // It stays for a moment before it goes out.
            let left = ((1. - gone) * 1.6).min(1.);
            let color = cx.style().colors.accent.opacity(0.16 * left);
            window.paint_quad(fill(bounds.dilate(AROUND), color).corner_radii(AROUND));
            window.request_animation_frame();
        }
    };
    canvas(look, light).absolute().inset_0()
}

fn with_more_above(bounds: Bounds<Pixels>, more: Pixels) -> Bounds<Pixels> {
    Bounds::from_corners(point(bounds.left(), bounds.top() - more), bounds.bottom_right())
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
    fn new(mut inside: E, axis: ScrollbarAxis) -> Self {
        let handle = inside.interactivity().tracked_scroll().cloned();
        Self { inside: Some(inside), handle, axis, has_bar: true }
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

    /// How far it goes on behind the tools of its page.
    fn behind(&self, bounds: Bounds<Pixels>, window: &Window, cx: &App) -> Pixels {
        let goes = self.axis != ScrollbarAxis::Horizontal;
        goes.then(|| goes_behind(bounds, window, cx)).flatten().unwrap_or_default()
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

    fn source_location(&self) -> Option<&'static Location<'static>> {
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
        let behind = self.behind(bounds, window, cx);
        let whole = with_more_above(bounds, behind);
        if behind > px(0.) {
            // It is that much higher for what is in it, which nobody has to scroll further for.
            let padding = &mut self.interactivity().base_style.padding.top;
            let own = padding.map_or(px(0.), |own| own.to_pixels(bounds.size.width.into(), window.rem_size()));
            *padding = Some((own + behind).into());
        }
        handle.goes_on_above(behind);
        let inside = self.inside_mut();
        let inside = within(window, |window| inside.prepaint(id, inspector, whole, state, window, cx));
        if self.axis != ScrollbarAxis::Horizontal {
            follow(handle, bounds, window, cx);
        }
        // Only now it's known how much there is, and how far the box goes. The bar stays out of round corners.
        let corners = &self.inside_mut().interactivity().base_style.corner_radii;
        let clear = |corner: Option<AbsoluteLength>| corner.map_or(px(0.), |it| it.to_pixels(window.rem_size()) * 0.6);
        let (above, below) = (clear(corners.top_right), clear(corners.bottom_right));
        let bar = self.has_bar.then(|| {
            let room = size(bounds.size.width, (bounds.size.height - above - below).max(px(0.)));
            let room = Bounds::new(bounds.origin + point(px(0.), above), room);
            window.with_id_beside("around", |window| bar(handle, self.axis, room, window, cx))
        });
        (inside, bar)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (state, handle): &mut Self::RequestLayoutState,
        (inside, bar): &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let behind = self.behind(bounds, window, cx);
        let whole = with_more_above(bounds, behind);
        let gone = -handle.offset().y;
        let light = window.surroundings::<Light>().filter(|_| behind > px(0.)).cloned();
        if let Some(light) = &light {
            light.paint(whole, gone, bounds, window);
        }
        self.inside_mut().paint(id, inspector, whole, state, inside, window, cx);
        if behind > px(0.) {
            let tools = Bounds::new(whole.origin, size(whole.size.width, behind));
            tools_veil(tools, gone, window, cx);
            if let Some(light) = &light {
                light.paint(whole, gone, tools, window);
            }
        } else if self.axis != ScrollbarAxis::Horizontal {
            scroll_edge(bounds, gone, window, cx);
        }
        if let Some(bar) = bar {
            window.with_id_beside("around", |window| bar.paint(window, cx));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_handle_counts_before_and_after() {
        let handle = ScrollHandle::new();
        let before = div().id("before").track_scroll(&handle).scrolls();
        let after = div().id("after").scrolls().track_scroll(&handle);
        handle.set_offset(point(px(0.), px(-40.)));
        for scrolling in [before, after] {
            assert_eq!(scrolling.handle.map(|its| its.offset().y), Some(px(-40.)));
        }
        assert!(div().id("alone").scrolls().handle.is_none());
    }
}
