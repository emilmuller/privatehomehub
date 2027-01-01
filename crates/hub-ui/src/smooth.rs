//! Nothing jumps. A [`Smooth`] is as high as what is in it, and when that changes, it glides there, and with it
//! everything below.
//!
//! What is in it has its full size from the first moment, so a click or a key never waits for the movement.
//!
//! In a chat, the list follows its end. It hears from here how much higher something is in each frame, and goes along.

use std::{cell::Cell, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Display, Edges, ElementId, FlexDirection, GlobalElementId, InspectorElementId, LayoutId,
    Length, Pixels, Pose, Size, Style, Window, div, point, posed, px, relative,
};
use web_time::Instant;

use crate::{
    motion::{Glide, MAKES_WAY, Moving, ROOM, USUAL},
    pull::pulls,
    turn::came_with_page,
};

/// What is this close is there.
const THERE: Pixels = px(0.5);

thread_local! {
    /// How many are moving, to notice whether one inside of another one is.
    static MOVING: Cell<usize> = const { Cell::new(0) };
    /// How much higher everything gets that has not arrived yet.
    static TO_COME: Cell<Pixels> = const { Cell::new(px(0.)) };
}

/// How much higher what was drawn since the last call still gets, for a window that has the size of what is in it.
pub(crate) fn take_to_come() -> Pixels {
    TO_COME.replace(px(0.))
}

/// For something that scrolls, once everything in it was drawn: it has only this much room left to get higher.
pub(crate) fn limit_to_come(room: Pixels) {
    TO_COME.set(TO_COME.get().min(room.max(px(0.))));
}

/// Lays its children out below each other. Without any it has no height, so something that comes and goes has one of
/// these around it that stays: `smooth("trouble").children(self.trouble.map(...))`.
pub fn smooth(id: impl Into<ElementId>) -> Smooth {
    let id = id.into();
    Smooth { id, gap: px(0.), glide: USUAL, opens: false, is_folded: false, from_bottom: false, children: Vec::new() }
}

pub struct Smooth {
    id: ElementId,
    gap: Pixels,
    glide: Glide,
    opens: bool,
    is_folded: bool,
    from_bottom: bool,
    children: Vec<AnyElement>,
}

impl Smooth {
    /// For a parent that has a gap between its children, which would show around nothing.
    pub fn in_gap(mut self, gap: Pixels) -> Self {
        self.gap = gap;
        self
    }

    /// For lines of a list, which make room faster than the parts of a page.
    pub fn as_list(mut self) -> Self {
        self.glide = ROOM;
        self
    }

    /// For something new, which has one of these to itself. It opens when it is drawn for the first time, and doesn't when
    /// it came with its page.
    pub fn opens(mut self, opens: bool) -> Self {
        self.opens = opens;
        self
    }

    /// Closes over its children while this is true. They stay in view until they are covered, and are gone after that,
    /// so give it the same ones whether it is open or not.
    pub fn folded(mut self, is_folded: bool) -> Self {
        self.is_folded = is_folded;
        self
    }

    /// For something at the bottom of the window. When what is in it gets higher or lower, its lower end stays where it is.
    pub fn from_bottom(mut self, from_bottom: bool) -> Self {
        self.from_bottom = from_bottom;
        self
    }
}

/// What somebody has just closed. It is still in view until it is covered, so its lines are needed until then.
pub struct JustClosed<K>(Vec<(K, Instant)>);

impl<K> Default for JustClosed<K> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<K: PartialEq> JustClosed<K> {
    /// Longer than anything takes to close.
    const CLOSES: Duration = Duration::from_millis(800);

    pub fn add(&mut self, key: K) {
        self.0.retain(|(_, since)| since.elapsed() < Self::CLOSES);
        self.0.push((key, Instant::now()));
    }

    pub fn has(&self, key: &K) -> bool {
        self.0.iter().any(|(closed, since)| closed == key && since.elapsed() < Self::CLOSES)
    }
}

/// The width of the window, and how often something in it was made wider or narrower.
type Room = (Pixels, usize);

/// How high it is, and how it gets higher or lower.
#[derive(Clone)]
struct Height {
    moving: Moving,
    /// The height it began with.
    from: Pixels,
    /// Whether it opens or closes, and does not only change.
    folds: bool,
    /// How high it was in the last frame.
    drawn: Pixels,
    /// How much room there was. A window or a list that people make wider changes heights at once.
    room: Room,
}

impl Height {
    fn at_rest(height: Pixels, room: Room) -> Self {
        Self { moving: Moving::at_rest(height.into()), from: height, folds: false, drawn: height, room }
    }

    fn now(&self) -> Pixels {
        px(self.moving.now()).max(px(0.))
    }

    fn to(&self) -> Pixels {
        px(self.moving.target())
    }

    /// How much of it there is, when it comes from nothing or goes there.
    fn part(&self) -> f32 {
        if !self.moving.moves() || (self.from > px(0.) && self.to() > px(0.)) {
            return if self.to() > px(0.) { 1. } else { 0. };
        }
        (self.now() / self.from.max(self.to())).clamp(0., 1.)
    }
}

pub struct Laid {
    /// All of them, at the size they want.
    inside: AnyElement,
    place: LayoutId,
    /// Set if the height was not up to the children in this frame.
    held: bool,
    moving: bool,
    /// How much of the gap above it there is, see [`Smooth::in_gap`].
    part: f32,
}

impl ParentElement for Smooth {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl Element for Smooth {
    type RequestLayoutState = Laid;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Laid) {
        let before = MOVING.get();
        let grown = window.grown();
        let room = room(window, cx);
        let height = id.and_then(|id| {
            window.with_element_state(id, |height: Option<Option<Height>>, window| {
                let height = height.flatten().or_else(|| self.opens.then(|| Height::at_rest(px(0.), room)));
                height.iter().for_each(|height| height.moving.keeps_time_with(window, cx));
                (height.clone(), height)
            })
        });
        let height = height.filter(|height| height.room == room && !cx.reduce_motion() && !came_with_page());
        let moving = height.as_ref().is_some_and(|height| height.moving.moves());
        if self.is_folded && !moving && height.as_ref().is_none_or(|height| height.to() == px(0.)) {
            self.children.clear();
        }
        let is_empty = self.children.is_empty();
        // What comes or goes also fades. In its first frame it has no height yet, and nothing of it is to be seen.
        let clear = height
            .as_ref()
            .filter(|height| if moving { height.folds } else { height.to() == px(0.) })
            .map_or(1., Height::part);
        let inside = div().flex().flex_col().flex_none().w_full().children(self.children.drain(..));
        let inside = inside.when(clear < 1., |this| this.opacity(clear));
        // What closes stays until it's covered. Everything else is gone already when this gets to know. It still fades, but
        // before what is below gets there.
        let mut inside = match self.is_folded || is_empty {
            true => inside.into_any_element(),
            false => posed("inside", inside).goes_from_within(Pose::AWAY, MAKES_WAY).into_any_element(),
        };
        let place = inside.request_layout(window, cx);
        let moves_inside = MOVING.get() > before;
        // Something inside that glides takes this one along.
        let held = height.as_ref().filter(|_| moving || !moves_inside).map(Height::now);
        if moving {
            MOVING.set(MOVING.get() + 1);
            window.request_animation_frame();
        }
        if let (Some(held), Some(height)) = (held, &height) {
            // This counts, and not what is in it.
            window.grows(grown - window.grown() + held - height.drawn);
        }
        let part = match height.filter(|_| held.is_some()) {
            Some(height) => height.part(),
            None if is_empty => 0.,
            None => 1.,
        };
        let style = Style {
            margin: Edges { top: (-self.gap * (1. - part)).into(), ..Edges::<Length>::zero() },
            display: Display::Flex,
            flex_direction: FlexDirection::Column,
            flex_shrink: 0.,
            size: Size { width: relative(1.).into(), height: held.map_or(Length::Auto, Into::into) },
            min_size: Size { width: px(0.).into(), height: px(0.).into() },
            ..Style::default()
        };
        let layout = window.request_layout(style, [place], cx);
        (layout, Laid { inside, place, held: held.is_some(), moving, part })
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        laid: &mut Laid,
        window: &mut Window,
        cx: &mut App,
    ) {
        let wanted = if self.is_folded { px(0.) } else { window.layout_bounds(laid.place).size.height };
        let room = room(window, cx);
        let mut folds = true;
        if let Some(id) = id {
            let starts;
            (starts, folds) = window.with_element_state(id, |height: Option<Option<Height>>, _| {
                let mut next = match height.flatten() {
                    Some(mut height) if laid.held && (height.to() - wanted).abs() > THERE => {
                        let from = bounds.size.height;
                        height.folds = from <= THERE || wanted <= THERE || (height.folds && height.moving.moves());
                        height.from = from;
                        height.moving.send(wanted.into(), self.glide, cx);
                        height
                    }
                    Some(height) if laid.held => height,
                    _ => Height::at_rest(wanted, room),
                };
                next.drawn = bounds.size.height;
                ((next.moving.moves(), next.folds), Some(next))
            });
            if starts || laid.moving {
                TO_COME.set(TO_COME.get() + wanted - bounds.size.height);
            }
            // Children can turn out to be nothing, which only shows when they are laid out. Then the gap above them goes too.
            if wanted == px(0.) && laid.part == 1. && self.gap != px(0.) {
                window.request_animation_frame();
            }
            if starts {
                window.request_animation_frame();
                laid.moving = true;
            }
        }
        let up = if self.from_bottom && laid.moving && !folds { bounds.size.height - wanted } else { px(0.) };
        let mask = laid.moving.then(|| mask(bounds, window));
        window.with_content_mask(mask, |window| {
            window.with_element_offset(point(px(0.), up), |window| laid.inside.prepaint(window, cx));
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        laid: &mut Laid,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let mask = laid.moving.then(|| mask(bounds, window));
        window.with_content_mask(mask, |window| laid.inside.paint(window, cx));
    }
}

fn room(window: &Window, cx: &App) -> Room {
    (window.viewport_size().width, pulls(cx))
}

/// Cuts at the bottom only, because shadows and rings may stick out at the sides.
fn mask(bounds: Bounds<Pixels>, window: &Window) -> gpui_kit::ContentMask<Pixels> {
    let whole = Bounds { origin: point(px(0.), px(0.)), size: window.viewport_size() };
    let top = bounds.top() - px(8.);
    let bounds = Bounds::from_corners(point(whole.left(), top), point(whole.right(), bounds.bottom()));
    gpui_kit::ContentMask { bounds, ..Default::default() }
}
