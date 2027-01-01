//! A list that follows its end glides there.
//!
//! Upstream's `list` jumps to its end in the frame in which something is added there: a new message moves the whole
//! chat up at once. Here the rows stay where they are in that frame, and then glide to where they belong, on a spring
//! like the ones of a Mac. A line that comes while they still move only gives the spring more to do, so an answer that
//! grows line by line moves up evenly. What is taken away glides in the same way, back down.
//!
//! The list remembers where its first and its last row were, the last time it was drawn ([`Follow::seen`]). Laying itself
//! out from the end up, as it does while it follows, it comes past one of them and sees how far that has moved
//! ([`Look::found`]). It then shows its rows that much lower. So what is still at the end stays where it is, and nothing
//! glides if something further up gets another height. For the frames after that, [`go_on`] moves it by a part of
//! the rest, as a wheel does, so that its layer only moves and no row is built again. Only if it can't scroll that way,
//! as when its rows don't fill it, are the rows laid out for each frame.
//!
//! It doesn't glide when it has only just come on the screen, when it got another width, or when nothing is to move.
//! What makes the list itself taller or shorter, such as a text field below it that grows, moves the rows at once.
//!
//! Rows that hang from the top and don't fill the list stay where they are until they do. Whatever gets higher there takes
//! the free room first ([`Follow::free`]), and only what is more than that moves them.
//!
//! A row may make room by itself for what comes into it, a little more in each frame. The list goes along with that at
//! once, or its end would lag behind. Whatever does so says it with [`Window::grows`]. For something in front of the end
//! of the list that gets higher, there is [`Window::moves_end_of_list`].
//!
//! Whoever scrolls up stops it. If more came than the list can show, it begins one screen before the end.

use std::time::Duration;

use gpui_scheduler::Instant;
use sum_tree::Bias;

use crate::{
    App, Bounds, Count, Edges, EntityId, FollowState, ListAlignment, ListItemSummary, ListOffset,
    ListSizingBehavior, ListState, Pixels, StateInner, Window,
    fast::{
        dependencies::StateVersion,
        layers::lists::{self, Scroll},
        page_wheel::ListWheelScroll,
    },
    px,
};

/// How long the spring takes for one swing if nothing held it back. It is there after about a quarter of a second.
const RESPONSE: f32 = 0.3;
/// What a list shows in its first moments came with it, also if it is measured a little later.
const COMES: Duration = Duration::from_millis(500);
/// What is less than this is not worth a glide, and ends one.
const LEAST: Pixels = px(0.5);
/// After a frame that took long, it goes on where it was and doesn't jump.
const LONGEST: f32 = 0.05;

/// What gets higher by itself in the frame that is being drawn.
#[derive(Default)]
pub(crate) struct Growth {
    /// In the list that lays out its rows.
    inside: Pixels,
    /// In front of the end of the list that comes next.
    in_front: Pixels,
}

impl Window {
    /// Says that something is this much higher than in the last frame, on its way to the height it will have. A list that
    /// it lies in and that follows its end moves by as much in this frame, and doesn't glide after it.
    pub fn grows(&mut self, by: Pixels) {
        self.retained_state.growth.inside += by;
    }

    /// What was said with [`Self::grows`] in this frame, for something that answers for all that is in it.
    pub fn grown(&self) -> Pixels {
        self.retained_state.growth.inside
    }

    /// Says that the end of the list that is laid out next lies this much further up, because of something in front of it.
    pub fn moves_end_of_list(&mut self, by: Pixels) {
        self.retained_state.growth.in_front = by;
    }
}

/// How a list that follows its end moves there. Held by the list's state.
#[derive(Default)]
pub(crate) struct Follow {
    /// The row at the top when the list was last drawn, and how far the list was scrolled into it.
    from: Option<ListOffset>,
    /// The last row, if it was in view.
    last_row: Option<Seen>,
    /// The room below the last row, in a list whose rows hang from its top.
    free: Pixels,
    /// How far the list still has to scroll to its end. Less than nothing if rows were taken away and it goes back.
    behind: Pixels,
    /// In pixels a second.
    speed: f32,
    since: Option<Instant>,
    /// Whether it may glide in the frame that is being laid out, and how much taller the list is than before.
    may_glide: Option<Pixels>,
    /// The list was moved by a part of its way, and is to be laid out where it is now.
    has_moved: bool,
    is_asked: bool,
    /// How much further up the end of the list lies because of something in front of it.
    in_front: Pixels,
    /// What was said about the list around this one.
    around: Pixels,
}

impl Follow {
    /// The rows in `old` were replaced by `count` others.
    pub(crate) fn spliced(&mut self, old: &std::ops::Range<usize>, count: usize) {
        self.has_moved = false;
        let now = |ix: usize| match () {
            () if old.contains(&ix) => None,
            () if old.end <= ix => Some(ix - old.len() + count),
            () => Some(ix),
        };
        self.from = self.from.and_then(|from| {
            Some(ListOffset {
                item_ix: now(from.item_ix)?,
                ..from
            })
        });
        self.last_row = self.last_row.and_then(|last| {
            Some(Seen {
                ix: now(last.ix)?,
                ..last
            })
        });
    }

    /// The rows that the list knows the place of, from the end up. With free room the last one moves as what is above it
    /// gets higher, and only the first one stays.
    fn seen(&self) -> [Option<Seen>; 2] {
        [
            self.last_row.filter(|_| self.free == px(0.)),
            self.from.map(|from| Seen {
                ix: from.item_ix,
                top: -from.offset_in_item,
            }),
        ]
    }

    /// The list has other rows altogether.
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    fn rest(&mut self) {
        self.behind = px(0.);
        self.speed = 0.;
        self.since = None;
        self.has_moved = false;
    }

    /// Goes a part of the way, and says how far that is.
    fn take(&mut self, seconds: f32) -> Pixels {
        let stiffness = std::f32::consts::TAU / RESPONSE;
        let (rest, fades) = (self.behind.0, (-stiffness * seconds).exp());
        let push = self.speed + stiffness * rest;
        let next = (rest + push * seconds) * fades;
        self.speed = (self.speed - stiffness * push * seconds) * fades;
        if next.abs() < LEAST.0 || next.signum() != rest.signum() {
            self.rest();
            return px(rest);
        }
        self.behind = px(next);
        px(rest - next)
    }
}

/// A row, and how far it was below the top of the list.
#[derive(Clone, Copy)]
struct Seen {
    ix: usize,
    top: Pixels,
}

/// Where a list that is laid out from its end up finds one of the rows it had.
pub(crate) struct Look {
    seen: [Option<Seen>; 2],
    taller: Pixels,
    height: Pixels,
    is_found: bool,
    moved: Pixels,
}

impl Look {
    /// For a list this high. If it `glides`, it is laid out where it is, and there is nothing to look for.
    pub(crate) fn new(state: &StateInner, height: Pixels, glides: bool) -> Self {
        let taller = state
            .follow
            .may_glide
            .filter(|_| !glides && state.follows());
        Self {
            seen: if taller.is_some() {
                state.follow.seen()
            } else {
                [None; 2]
            },
            taller: taller.unwrap_or_default(),
            height,
            is_found: false,
            moved: px(0.),
        }
    }

    /// Whether the list has to lay out more rows, although those it has fill it but for `left`.
    pub(crate) fn goes_on(&self, left: Pixels) -> bool {
        !self.is_found && left > -self.height && self.seen.iter().any(Option::is_some)
    }

    /// The row `ix` is laid out, and `left` is what the rows from there on leave of the list's height.
    pub(crate) fn found(
        &mut self,
        ix: usize,
        left: &mut Pixels,
        state: &StateInner,
        window: &Window,
    ) {
        let was = self.seen.iter().flatten().find(|seen| seen.ix == ix);
        if let Some(was) = was.copied().filter(|_| !self.is_found) {
            self.is_found = true;
            let growth = state.follow.in_front + window.retained_state.growth.inside;
            let mut at_once = growth - self.taller;
            let free = state.follow.free;
            if free > px(0.) {
                at_once = (at_once - free).max(px(0.));
            }
            self.moves(was.top - at_once - *left, left);
        }
    }

    /// The list has all rows that it needs. More came than it can show if the row isn't among them.
    pub(crate) fn ends(&mut self, left: &mut Pixels) {
        if self.goes_on(px(0.)) && *left <= -self.height {
            self.moves(self.height, left);
        }
    }

    fn moves(&mut self, by: Pixels, left: &mut Pixels) {
        if by.abs() >= LEAST {
            self.moved = by.clamp(-self.height, self.height);
            *left += self.moved;
        }
    }

    /// How far the list still has to scroll, if it is at `top` now. Rows that don't fill it lie at its top, so it can't go
    /// back further than to there.
    pub(crate) fn behind(&self, state: &StateInner, top: &ListOffset) -> Pixels {
        match state.alignment {
            ListAlignment::Top => self.moved.max(-state.scroll_top(top).max(px(0.))),
            ListAlignment::Bottom => self.moved,
        }
    }
}

impl StateInner {
    fn follows(&self) -> bool {
        matches!(self.follow_state, FollowState::Tail { is_following: true })
    }

    /// How far down it can be scrolled.
    fn scroll_end(&self) -> Pixels {
        let padding = self.last_padding.unwrap_or_default();
        let height = self
            .last_layout_bounds
            .map_or(px(0.), |bounds| bounds.size.height);
        (self.items.summary().height + padding.top + padding.bottom - height).max(px(0.))
    }

    /// Whether the list was moved by a part of its way to the end, and nothing else happened since.
    pub(crate) fn glides(&self) -> bool {
        self.follow.has_moved
            && self.follow.may_glide == Some(px(0.))
            && self.is_known_from(self.logical_scroll_top().item_ix)
    }

    /// Whether the rows from this one on have the height that the list knows of.
    fn is_known_from(&self, ix: usize) -> bool {
        let mut cursor = self.items.cursor::<Count>(());
        cursor.seek(&Count(ix), Bias::Right);
        let end = Count(self.items.summary().count);
        let rows: ListItemSummary = cursor.summary(&end, Bias::Right);
        rows.fast_unrendered.0 == 0
    }

    /// How far it still has to scroll to its end, if that is further down and it can scroll there.
    fn rest(&self) -> Option<Pixels> {
        let from = self
            .follow
            .from
            .filter(|from| from.offset_in_item >= px(0.))?;
        let rest = self.scroll_end() - self.scroll_top(&from);
        (self.follow.behind > px(0.) && rest > px(0.) && self.is_known_from(from.item_ix))
            .then_some(rest)
    }

    /// The rows are laid out, and nothing in them has said yet how much higher it is.
    pub(crate) fn counts_growth(&self, window: &mut Window) {
        window.retained_state.growth.inside = px(0.);
    }

    /// Whether the list was laid out where it had glided to, although something in it gets higher by itself. It has to go
    /// along with that, and is laid out again.
    pub(crate) fn goes_along(&mut self, window: &mut Window) -> bool {
        let growth = &mut window.retained_state.growth;
        if !self.glides() || (growth.inside == px(0.) && self.follow.in_front == px(0.)) {
            return false;
        }
        growth.inside = px(0.);
        self.follow.has_moved = false;
        true
    }

    /// The list is laid out from its end up, and has `behind` left to scroll.
    pub(crate) fn begins_to_glide(&mut self, behind: Pixels) {
        self.follow.behind = behind;
        self.follow.has_moved = false;
    }
}

/// Called before a list lays out its rows.
pub(crate) fn begin(
    state: &mut StateInner,
    sizing: ListSizingBehavior,
    bounds: Bounds<Pixels>,
    padding: Edges<Pixels>,
    window: &mut Window,
    cx: &App,
) {
    let may_glide = has_been_here(window, &state.version, cx)
        && state.follows()
        && sizing == ListSizingBehavior::Auto
        && !cx.reduce_motion();
    let before = state.last_layout_bounds.zip(state.last_padding);
    state.follow.may_glide = before
        .filter(|(before, was)| {
            may_glide && before.size.width == bounds.size.width && *was == padding
        })
        .map(|(before, _)| bounds.size.height - before.size.height);
    if state.follow.may_glide.is_none() {
        state.follow.rest();
    }
    let growth = &mut window.retained_state.growth;
    state.follow.in_front = std::mem::take(&mut growth.in_front);
    state.follow.around = std::mem::take(&mut growth.inside);
}

/// Called once it has, scrolled to `top`.
pub(crate) fn end(state: &mut StateInner, top: ListOffset, window: &mut Window, cx: &App) {
    let follow = &mut state.follow;
    window.retained_state.growth.inside = follow.around;
    let last = state
        .items
        .summary()
        .count
        .checked_sub(1)
        .map(|ix| ListOffset {
            item_ix: ix,
            ..ListOffset::default()
        });
    follow.may_glide = None;
    follow.has_moved = false;
    follow.from = Some(top).filter(|top| last.is_some_and(|last| top.item_ix <= last.item_ix));
    if follow.behind == px(0.) {
        follow.rest();
    } else if follow.since.is_none() {
        follow.since = Some(window.glide_time(cx));
    }
    let height = state.last_layout_bounds.unwrap_or_default().size.height;
    let padding = state.last_padding.unwrap_or_default();
    let free = height - state.items.summary().height - padding.top - padding.bottom;
    let hangs = state.alignment == ListAlignment::Top && state.is_known_from(0);
    state.follow.free = if hangs { free.max(px(0.)) } else { px(0.) };
    let seen = last.map(|last| Seen {
        ix: last.item_ix,
        top: state.scroll_top(&last) - state.scroll_top(&top),
    });
    state.follow.last_row =
        seen.filter(|last| last.top < height && state.is_known_from(top.item_ix));
}

/// Whether a list has been on the screen for a moment.
fn has_been_here(window: &mut Window, version: &StateVersion, cx: &App) -> bool {
    let now = cx.background_executor().now();
    let id = lists::list_id(window, version);
    window.with_element_state(&id, |came: Option<Came>, _| {
        let came = came.unwrap_or(Came(now));
        (now.saturating_duration_since(came.0) >= COMES, came)
    })
}

struct Came(Instant);

/// Called when a list is painted in `view`: goes on in the next frame if it isn't at its end yet.
pub(crate) fn go_on(list: &ListState, view: EntityId, window: &mut Window) {
    let follow = &mut list.0.borrow_mut().follow;
    if follow.behind == px(0.) || std::mem::replace(&mut follow.is_asked, true) {
        return;
    }
    let (list, wheel) = (list.clone(), ListWheelScroll::new(window));
    window.on_next_frame(move |window, cx| {
        let state = &mut *list.0.borrow_mut();
        state.follow.is_asked = false;
        let now = window.glide_time(cx);
        let Some(since) = state.follow.since.filter(|_| state.follows()) else {
            state.follow.rest();
            return;
        };
        state.follow.since = Some(now);
        let seconds = now.saturating_duration_since(since).as_secs_f32();
        let goes_up = state.follow.behind > px(0.);
        if let Some(rest) = state.rest() {
            state.follow.behind = rest;
        }
        let part = state.follow.take(seconds.min(LONGEST));
        let Some(from) = state.follow.from.as_mut() else {
            return;
        };
        from.offset_in_item += part;
        state
            .follow
            .last_row
            .iter_mut()
            .for_each(|last| last.top -= part);
        let (from, end) = (*from, state.scroll_end());
        if goes_up && from.offset_in_item >= px(0.) && end > px(0.) {
            let is_there = state.follow.behind == px(0.);
            let top = if is_there {
                end
            } else {
                state.scroll_top(&from).min(end)
            };
            state.set_scroll_anchor(Some(state.list_offset_at_y(top)), Scroll::Continuous);
            state.follow.has_moved = true;
            lists::note_wheel(window, &state.version, &wheel, view);
        } else {
            state.version.bump();
        }
        cx.notify(view);
    });
}
