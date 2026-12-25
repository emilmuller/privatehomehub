//! Nothing jumps. A [`Smooth`] is as high as what is in it, and when that changes, it glides there, and with it
//! everything below.
//!
//! What is in it has its full size from the first moment, so a click or a key never waits for the movement.

use std::{cell::Cell, iter::Peekable, time::Instant};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Display, Edges, ElementId, FlexDirection, GlobalElementId, InspectorElementId, LayoutId,
    Length, Pixels, Size, Style, Window, div, point, px, relative,
};

use crate::{
    motion::{FOLD, settle},
    pull::pulls,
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

/// Lays its children out below each other. Without any it has no height, so something that comes and goes has one of
/// these around it that stays: `smooth("trouble").children(self.trouble.map(...))`.
pub fn smooth(id: impl Into<ElementId>) -> Smooth {
    Smooth { id: id.into(), gap: px(0.), is_folded: false, from_bottom: false, children: Vec::new() }
}

pub struct Smooth {
    id: ElementId,
    gap: Pixels,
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

/// One line of a tree, for [`branches`].
pub struct Branch {
    pub line: AnyElement,
    pub depth: usize,
    /// For a line that has others in it: an id, and whether it is open.
    pub opens: Option<(ElementId, bool)>,
}

/// A tree as a list of lines with `gap` between them, each one followed by those in it. When somebody opens or closes one
/// of them, what is in it unfolds and what is below it glides along. The lines in a closed one can be left out, except
/// right after it was open ([`JustClosed`]).
pub fn branches(lines: impl IntoIterator<Item = Branch>, gap: Pixels) -> Vec<AnyElement> {
    fn below(depth: usize, gap: Pixels, lines: &mut Peekable<impl Iterator<Item = Branch>>) -> Vec<AnyElement> {
        let mut all = Vec::new();
        while let Some(branch) = lines.next_if(|branch| branch.depth >= depth) {
            all.push(branch.line);
            if let Some((id, is_open)) = branch.opens {
                let inside = below(branch.depth + 1, gap, lines);
                let inside = (!inside.is_empty()).then(|| div().flex().flex_col().gap(gap).children(inside));
                all.push(smooth(id).in_gap(gap).folded(!is_open).children(inside).into_any_element());
            }
        }
        all
    }
    below(0, gap, &mut lines.into_iter().peekable())
}

/// What somebody has just closed. It is still in view until it is covered, so its lines are needed until then.
pub struct JustClosed<K>(Vec<(K, Instant)>);

impl<K> Default for JustClosed<K> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<K: PartialEq> JustClosed<K> {
    pub fn add(&mut self, key: K) {
        self.0.retain(|(_, since)| since.elapsed() < FOLD * 2);
        self.0.push((key, Instant::now()));
    }

    pub fn has(&self, key: &K) -> bool {
        self.0.iter().any(|(closed, since)| closed == key && since.elapsed() < FOLD * 2)
    }
}

/// The width of the window, and how often something in it was made wider or narrower.
type Room = (Pixels, usize);

#[derive(Clone, Copy)]
struct Glide {
    from: Pixels,
    to: Pixels,
    since: Instant,
    /// Whether it opens or closes, and does not only change.
    folds: bool,
    /// How much room there was. A window or a list that people make wider changes heights at once.
    room: Room,
}

impl Glide {
    fn now(&self) -> Pixels {
        let t = (self.since.elapsed().as_secs_f32() / FOLD.as_secs_f32()).min(1.);
        self.from + (self.to - self.from) * settle(t)
    }

    /// How much of it there is, when it comes from nothing or goes there.
    fn part(&self) -> f32 {
        if self.is_there() || (self.from > px(0.) && self.to > px(0.)) {
            return if self.to > px(0.) { 1. } else { 0. };
        }
        self.now() / self.from.max(self.to)
    }

    fn is_there(&self) -> bool {
        self.from == self.to || self.since.elapsed() >= FOLD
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
        let glide = id.and_then(|id| {
            window.with_element_state(id, |glide: Option<Option<Glide>>, _| {
                let glide = glide.flatten();
                (glide, glide)
            })
        });
        let glide = glide.filter(|glide| glide.room == room(window, cx) && !cx.reduce_motion());
        let moving = glide.is_some_and(|glide| !glide.is_there());
        if self.is_folded && !moving && glide.is_none_or(|glide| glide.to == px(0.)) {
            self.children.clear();
        }
        let is_empty = self.children.is_empty();
        let mut inside =
            div().flex().flex_col().flex_none().w_full().children(self.children.drain(..)).into_any_element();
        let place = inside.request_layout(window, cx);
        let moves_inside = MOVING.get() > before;
        // Something inside that glides takes this one along.
        let held = glide.filter(|_| moving || !moves_inside).map(|glide| glide.now());
        if moving {
            MOVING.set(MOVING.get() + 1);
            window.request_animation_frame();
        }
        let part = match glide.filter(|_| held.is_some()) {
            Some(glide) => glide.part(),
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
            (starts, folds) = window.with_element_state(id, |glide: Option<Option<Glide>>, _| {
                let still = Glide { from: wanted, to: wanted, since: Instant::now(), folds: false, room };
                let next = match glide.flatten() {
                    Some(glide) if laid.held && (glide.to - wanted).abs() > THERE => {
                        let from = bounds.size.height;
                        let folds = from <= THERE || wanted <= THERE || (glide.folds && !glide.is_there());
                        Glide { from, to: wanted, folds, ..still }
                    }
                    Some(glide) if laid.held => glide,
                    _ => still,
                };
                ((next.from != next.to && !next.is_there(), next.folds), Some(next))
            });
            if starts || laid.moving {
                TO_COME.set(TO_COME.get() + wanted - bounds.size.height);
            }
            // Children can turn out to be nothing, which only shows when they are laid out.
            if wanted == px(0.) && laid.part == 1. {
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
