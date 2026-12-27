//! What somebody clicks grows into the page that it opens, as a photo does on a Mac: the cover of an album goes from its
//! card to the top of the album, and back again. It only comes from what was clicked. A page that opens from somewhere
//! else, such as a sidebar, is simply there, even if its cover was to be seen on the page before.
//!
//! ```ignore
//! // On both pages, each with the size that it has there.
//! travels(album, size(relative(1.), relative(1.)), move |size, window, cx| cover.draw(size, window, cx))
//! ```

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::{Rc, Weak},
    time::Duration,
};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, ElementId, GlobalElementId, InspectorElementId, LayoutId, Length, Pixels,
    Size, Style, Window, WindowId, bounds, point, px, size,
};
use web_time::Instant;

use crate::motion::{Moves as _, PHOTO_OPENS, mix};

/// After this long it is so close that nobody sees a difference.
pub(crate) const TRIP: Duration = Duration::from_millis(250);

/// What opens later than this after a click has nothing to do with it, or took so long that nobody expects it to move.
const SOON: Duration = Duration::from_secs(1);

/// Something that is on one page and on the next, and goes from the one place to the other. `key` says what it is, and is
/// the same on both. `draw` gets the size that it has on the way, so it is for what looks right in every size: a picture,
/// a cover with a name on it. Use it where the one place is gone when the other comes, and not for two that stay side by
/// side. Small signs in a list or at the top of a page don't travel, because nothing does that on a Mac either.
pub fn travels<E: IntoElement>(
    key: impl Into<ElementId>,
    size: Size<impl Into<Length> + Clone + std::fmt::Debug + Default + PartialEq>,
    draw: impl FnOnce(Size<Pixels>, &mut Window, &mut App) -> E + 'static,
) -> Travels {
    let size = Size { width: size.width.into(), height: size.height.into() };
    Travels {
        key: key.into(),
        size,
        draw: Some(Box::new(|size, window, cx| draw(size, window, cx).into_any_element())),
    }
}

type Draw = Box<dyn FnOnce(Size<Pixels>, &mut Window, &mut App) -> AnyElement>;

pub struct Travels {
    key: ElementId,
    size: Size<Length>,
    draw: Option<Draw>,
}

/// One of the places where something is. Gpui keeps it for as long as it is there.
struct Place {
    /// The path of the element that draws it.
    id: String,
    /// Where it is in the last frame, if somebody can see it there, which is somewhere on the way while it travels.
    shown: Cell<Option<Bounds<Pixels>>>,
    trip: RefCell<Option<Trip>>,
    /// The place it came from, where it goes back to.
    came_from: RefCell<Option<String>>,
}

/// What there is to draw in a place.
pub struct Drawn {
    place: Rc<Place>,
    /// Where somebody can see it.
    shown: Option<Bounds<Pixels>>,
    /// `None` while it is on its way, or somewhere else.
    item: Option<AnyElement>,
}

struct Trip {
    from: Bounds<Pixels>,
    /// The place it came from. That is empty now, even if the page around it can still be seen.
    left: Weak<Place>,
    /// By the clock that everything in the window glides by.
    since: Instant,
}

impl Trip {
    fn is_over(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.since) > TRIP
    }
}

thread_local! {
    static PLACES: RefCell<HashMap<(WindowId, ElementId), Vec<Weak<Place>>>> = RefCell::default();
}

/// Where the last click was, if it can be what this page came from.
fn clicked_just_now(window: &Window) -> Option<Bounds<Pixels>> {
    window.last_clicked().filter(|clicked| clicked.at.elapsed() < SOON).map(|clicked| clicked.bounds)
}

fn between(from: Bounds<Pixels>, to: Bounds<Pixels>, share: f32) -> Bounds<Pixels> {
    let mix = |from: Pixels, to: Pixels| px(mix(from.into(), to.into(), share));
    // Something that goes too far doesn't get smaller than nothing.
    let long = |from: Pixels, to: Pixels| mix(from, to).max(px(1.));
    bounds(
        point(mix(from.left(), to.left()), mix(from.top(), to.top())),
        size(long(from.size.width, to.size.width), long(from.size.height, to.size.height)),
    )
}

impl Place {
    fn new(id: String) -> Rc<Self> {
        Rc::new(Self { id, shown: Cell::default(), trip: RefCell::default(), came_from: RefCell::default() })
    }

    /// Goes on a trip from where the same thing was until now, if somebody just clicked it there, or if it came there
    /// from here.
    fn arrive(self: &Rc<Self>, others: &mut Vec<Weak<Self>>, clicked: Option<Bounds<Pixels>>, now: Instant) {
        others.retain(|other| other.strong_count() > 0);
        let from = others.iter().filter_map(Weak::upgrade).find_map(|other| {
            // Where it is in several places on a page, it goes to the first one, and is in the others already.
            let from = other.shown.get().filter(|_| !other.is_empty(others, now))?;
            let goes_back = other.came_from.borrow().as_ref() == Some(&self.id);
            let was_clicked = clicked.is_some_and(|clicked| clicked.contains(&from.center()));
            (goes_back || was_clicked).then_some((from, other))
        });
        if let Some((from, left)) = from {
            *self.trip.borrow_mut() = Some(Trip { from, left: Rc::downgrade(&left), since: now });
            *self.came_from.borrow_mut() = Some(left.id.clone());
        }
        others.push(Rc::downgrade(self));
    }

    /// Whether it is on its way from here to another place.
    fn is_empty(self: &Rc<Self>, others: &[Weak<Self>], now: Instant) -> bool {
        others.iter().filter_map(Weak::upgrade).any(|other| {
            let trip = other.trip.borrow();
            trip.as_ref().is_some_and(|trip| !trip.is_over(now) && trip.left.ptr_eq(&Rc::downgrade(self)))
        })
    }

    /// Where it is on the way, or nothing once it is there.
    fn on_the_way(&self, to: Bounds<Pixels>, now: Instant) -> Option<Bounds<Pixels>> {
        let mut trip = self.trip.borrow_mut();
        let at = trip.as_ref().filter(|trip| !trip.is_over(now));
        let at = at.map(|trip| between(trip.from, to, PHOTO_OPENS.share(now.saturating_duration_since(trip.since))));
        if at.is_none() {
            *trip = None;
        }
        at
    }
}

impl Element for Travels {
    type RequestLayoutState = ();
    type PrepaintState = Option<Drawn>;

    fn id(&self) -> Option<ElementId> {
        Some(self.key.clone())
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
        let style = Style { size: self.size, flex_shrink: 0., ..Style::default() };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        to: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Drawn> {
        let (now, draw) = (window.glide_time(cx), self.draw.take()?);
        let key = (window.window_handle().window_id(), self.key.clone());
        let mut others = PLACES.with_borrow_mut(|places| places.remove(&key)).unwrap_or_default();
        let id = id?;
        let place = window.with_element_state(id, |known: Option<Rc<Place>>, window| {
            let place = known.unwrap_or_else(|| {
                let place = Place::new(id.to_string());
                place.arrive(&mut others, clicked_just_now(window), now);
                place
            });
            (place.clone(), place)
        });
        if cx.reduce_motion() {
            *place.trip.borrow_mut() = None;
        }
        let is_empty = place.is_empty(&others, now);
        PLACES.with_borrow_mut(|places| places.insert(key, others));
        if is_empty {
            window.request_animation_frame();
            return Some(Drawn { place, shown: None, item: None });
        }
        let on_the_way = place.on_the_way(to, now);
        let at = on_the_way.unwrap_or(to);
        let shown = window.content_mask().bounds.contains(&at.center()).then_some(at);
        let mut item = draw(at.size, window, cx);
        item.layout_as_root(at.size.map(AvailableSpace::Definite), window, cx);
        if on_the_way.is_none() {
            item.prepaint_at(at.origin, window, cx);
            return Some(Drawn { place, shown, item: Some(item) });
        }
        // On the way it is above both pages, and no list cuts it off.
        window.request_animation_frame();
        window.defer_draw(item, at.origin, 0, None);
        Some(Drawn { place, shown, item: None })
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        drawn: &mut Option<Drawn>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(drawn) = drawn else { return };
        drawn.place.shown.set(drawn.shown);
        if let Some(item) = &mut drawn.item {
            item.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(left: f32, wide: f32) -> Bounds<Pixels> {
        bounds(point(px(left), px(0.)), size(px(wide), px(wide)))
    }

    /// A click on something around it, such as its card.
    fn click(left: f32, wide: f32) -> Option<Bounds<Pixels>> {
        Some(at(left, wide))
    }

    #[test]
    fn it_only_goes_between_what_was_clicked_and_what_that_opened() {
        let start = Instant::now();
        let comes = |id: &str, places: &mut Vec<Weak<Place>>, clicked| {
            let place = Place::new(id.to_owned());
            place.arrive(places, clicked, start);
            place
        };
        let is_on_the_way = |place: &Rc<Place>| place.on_the_way(at(300., 112.), start).is_some();

        // It is there first, and then goes to the page that a click on its card opens.
        let mut places = Vec::new();
        let on_card = comes("card", &mut places, click(0., 200.));
        assert!(!is_on_the_way(&on_card));
        on_card.shown.set(Some(at(8., 48.)));
        let on_page = comes("page", &mut places, click(0., 200.));
        assert!(on_card.is_empty(&places, start) && !on_page.is_empty(&places, start));
        assert_eq!(on_page.on_the_way(at(300., 112.), start), Some(at(8., 48.)));
        let half = on_page.on_the_way(at(300., 112.), start + TRIP / 3).unwrap();
        assert!(half.left() > px(100.) && half.size.width > px(60.), "{half:?}");
        let end = on_page.on_the_way(at(300., 112.), start + TRIP).unwrap();
        assert!((end.left() - px(300.)).abs() < px(1.), "{end:?}");

        // A button that goes back is somewhere else, and it turns around where it is. In a second place on that page it
        // is there already.
        drop(on_card);
        on_page.shown.set(Some(at(120., 80.)));
        let back = comes("card", &mut places, click(600., 20.));
        assert_eq!(back.on_the_way(at(8., 48.), start), Some(at(120., 80.)));
        assert!(!is_on_the_way(&comes("card", &mut places, click(600., 20.))));

        // From a click in a sidebar, without one, and from where nobody saw it, it doesn't go anywhere.
        for (shown, clicked) in
            [(Some(at(8., 48.)), click(600., 200.)), (Some(at(8., 48.)), None), (None, click(0., 200.))]
        {
            let mut places = Vec::new();
            let on_list = comes("list", &mut places, None);
            on_list.shown.set(shown);
            assert!(!is_on_the_way(&comes("page", &mut places, clicked)), "{clicked:?}");
        }
    }
}
