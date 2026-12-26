//! What somebody clicks goes along to the page that it opens: the picture of a person flies from its card to its place on
//! their page, and back again. So people see where they went, and that it's still about the same.
//!
//! ```ignore
//! // On both pages, each with the size that it has there.
//! travels(id, size(px(48.), px(48.)), move |size, _, _| Avatar::new(name).of(id).size(size.width))
//! ```

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, ElementId, GlobalElementId, InspectorElementId, LayoutId, Length, Pixels,
    Point, Size, Style, Window, WindowId, bounds, point, px, size,
};

use crate::motion::{GLIDE, mix};

/// After this long it is so close that nobody sees a difference.
pub(crate) const TRIP: Duration = Duration::from_millis(330);

/// Something that is on one page and on the next, and goes from the one place to the other. `key` says what it is, and is
/// the same on both. `draw` gets the size that it has on the way, so it is for what looks right in every size: a picture,
/// an icon, a cover with a name on it. Use it where the one place is gone when the other comes, and not for two that stay side by side.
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
#[derive(Default)]
struct Place {
    /// Where it is in the last frame, if somebody can see it there, which is somewhere on the way while it travels.
    shown: Cell<Option<Bounds<Pixels>>>,
    trip: RefCell<Option<Trip>>,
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
    since: Instant,
}

impl Trip {
    fn is_over(&self) -> bool {
        self.since.elapsed() >= TRIP
    }
}

thread_local! {
    static PLACES: RefCell<HashMap<(WindowId, ElementId), Vec<Weak<Place>>>> = RefCell::default();
}

/// How much of the way it has gone after so many seconds. It follows a spring that goes a little too far and comes back.
pub(crate) fn share(seconds: f32) -> f32 {
    let (frequency, damping) = GLIDE.canonical();
    let swing = frequency * (1. - damping * damping).max(0.).sqrt();
    let turned = swing * seconds;
    1. - (-damping * frequency * seconds).exp() * (turned.cos() + damping * frequency / swing * turned.sin())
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
    /// Goes on a trip from where the same thing was until now, if somebody could see it there. Out of several places it's
    /// the one next to the pointer, because that is the one they clicked.
    fn arrive(self: &Rc<Self>, others: &mut Vec<Weak<Self>>, pointer: Point<Pixels>, now: Instant) {
        others.retain(|other| other.strong_count() > 0);
        let all: Vec<_> = others.iter().filter_map(Weak::upgrade).collect();
        // Where it is in several places on a page, it goes to the first one, and is in the others already.
        let seen =
            all.iter().filter(|other| !other.is_empty(others)).filter_map(|other| Some((other.shown.get()?, other)));
        let away = |from: &Bounds<Pixels>| f32::from((from.center() - pointer).magnitude() as f32);
        if let Some((from, left)) = seen.min_by(|(one, _), (other, _)| away(one).total_cmp(&away(other))) {
            *self.trip.borrow_mut() = Some(Trip { from, left: Rc::downgrade(left), since: now });
        }
        others.push(Rc::downgrade(self));
    }

    /// Whether it is on its way from here to another place.
    fn is_empty(self: &Rc<Self>, others: &[Weak<Self>]) -> bool {
        others.iter().filter_map(Weak::upgrade).any(|other| {
            let trip = other.trip.borrow();
            trip.as_ref().is_some_and(|trip| !trip.is_over() && trip.left.ptr_eq(&Rc::downgrade(self)))
        })
    }

    /// Where it is on the way, or nothing once it is there.
    fn on_the_way(&self, to: Bounds<Pixels>, now: Instant) -> Option<Bounds<Pixels>> {
        let mut trip = self.trip.borrow_mut();
        let at = trip.as_ref().filter(|trip| !trip.is_over());
        let at = at.map(|trip| between(trip.from, to, share(now.duration_since(trip.since).as_secs_f32())));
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
        let (now, draw) = (Instant::now(), self.draw.take()?);
        let key = (window.window_handle().window_id(), self.key.clone());
        let mut others = PLACES.with_borrow_mut(|places| places.remove(&key)).unwrap_or_default();
        let place = window.with_element_state(id?, |known: Option<Rc<Place>>, window| {
            let place = known.unwrap_or_else(|| {
                let place = Rc::<Place>::default();
                place.arrive(&mut others, window.mouse_position(), now);
                place
            });
            (place.clone(), place)
        });
        if cx.reduce_motion() {
            *place.trip.borrow_mut() = None;
        }
        let is_empty = place.is_empty(&others);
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

    #[test]
    fn it_goes_from_the_old_place_to_the_new_one() {
        let (start, mut places) = (Instant::now(), Vec::new());
        let card = Rc::new(Place::default());
        card.arrive(&mut places, point(px(0.), px(0.)), start);
        assert!(card.on_the_way(at(0., 48.), start).is_none(), "it was there first");
        card.shown.set(Some(at(0., 48.)));
        let page = Rc::new(Place::default());
        page.arrive(&mut places, point(px(0.), px(0.)), start);
        assert!(card.is_empty(&places) && !page.is_empty(&places));
        assert_eq!(page.on_the_way(at(300., 112.), start), Some(at(0., 48.)));
        let half = page.on_the_way(at(300., 112.), start + TRIP / 3).unwrap();
        assert!(half.left() > px(100.) && half.size.width > px(60.), "{half:?}");
        let end = page.on_the_way(at(300., 112.), start + TRIP).unwrap();
        assert!((end.left() - px(300.)).abs() < px(1.), "{end:?}");
    }

    #[test]
    fn it_turns_around_where_it_is() {
        let (start, mut places) = (Instant::now(), Vec::new());
        let page = Rc::new(Place::default());
        page.arrive(&mut places, point(px(0.), px(0.)), start);
        page.shown.set(Some(at(120., 80.)));
        let card = Rc::new(Place::default());
        card.arrive(&mut places, point(px(0.), px(0.)), start);
        assert_eq!(card.on_the_way(at(0., 48.), start), Some(at(120., 80.)));
    }

    #[test]
    fn it_comes_from_the_place_that_somebody_clicked() {
        let (start, mut places) = (Instant::now(), Vec::new());
        let both = [10., 500.].map(|left| {
            let place = Rc::new(Place::default());
            place.arrive(&mut places, point(px(0.), px(0.)), start);
            (place, left)
        });
        for (place, left) in &both {
            place.shown.set(Some(at(*left, 40.)));
        }
        let page = Rc::new(Place::default());
        page.arrive(&mut places, point(px(505.), px(20.)), start);
        assert_eq!(page.on_the_way(at(200., 100.), start), Some(at(500., 40.)));
    }

    #[test]
    fn it_goes_to_one_place_only() {
        let (start, mut places) = (Instant::now(), Vec::new());
        let page = Rc::new(Place::default());
        page.arrive(&mut places, point(px(0.), px(0.)), start);
        page.shown.set(Some(at(120., 80.)));
        let both = [(); 2].map(|()| {
            let place = Rc::new(Place::default());
            place.arrive(&mut places, point(px(0.), px(0.)), start);
            place
        });
        assert_eq!(both.map(|place| place.on_the_way(at(0., 48.), start).is_some()), [true, false]);
    }

    #[test]
    fn nothing_comes_from_where_nobody_saw_it() {
        let (start, mut places) = (Instant::now(), Vec::new());
        let gone = Rc::new(Place::default());
        gone.arrive(&mut places, point(px(0.), px(0.)), start);
        let page = Rc::new(Place::default());
        page.arrive(&mut places, point(px(0.), px(0.)), start);
        assert!(page.on_the_way(at(0., 48.), start).is_none());
    }
}
