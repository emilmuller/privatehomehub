//! The wall in the widget and on Home: whole notes, as large as there is room, so that they can be read from a few steps
//! away. The newest one is the largest.

use std::{collections::HashSet, rc::Rc};

use gpui_kit::component::input::Escape;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, Hsla, MouseButton, Pixels, Role, ScrollEvent, Size,
    Subscription, Window, div, px, size,
};
use hub_app::{InTab, Thing, show};
use hub_client::protocol::Post;
use hub_files_ui::{Shelf, Shot};
use hub_ui::{
    ActiveStyle, HomeTile, Icon, KeyboardFocus, Leaf, Picked, Scrolls, StyledText, TILE_RADIUS, Toolbar, Turn, high,
    motion::Appears, region, screen, tile_icon, tile_name, wide,
};
use hub_views::notes::in_full;
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::{
    POSTS, SIGN, alone,
    composer::{Composer, GoesOn, Wrote},
    feed::show_newest,
    note::{Foot, OnPress, Place, foot_high, paper, paper_with},
    notes::Notes,
    outbox::{Outbox, State},
    outcomes::Outcomes,
};

/// Between several notes, and from them to the edges.
const GAP: Pixels = px(8.);
const EDGE: Pixels = px(10.);
/// How much a note needs at least to be read, for [`wide`] and [`high`].
const LEAST: (f32, f32) = (140., 128.);
/// How much of the height is for everything but the words while somebody writes, for [`high`].
const FRAME: f32 = 64.;

/// The wall in a pane, such as a widget. Whoever wants to see more of it turns the mouse wheel, and can write a note right
/// there.
pub struct WallWidget {
    notes: Entity<Notes>,
    outbox: Entity<Outbox>,
    /// Knows what the hub made of them by itself.
    outcomes: Entity<Outcomes>,
    /// Those that the hub had once. What it has no more is gone, although it was sent from here a moment ago.
    seen: HashSet<Uuid>,
    shelf: Shelf,
    room: Size<Pixels>,
    leaf: Leaf,
    writing: Option<Writing>,
    /// Somebody chose that from a menu, which is in a window of its own.
    is_asked: bool,
    /// Around the field.
    field: FocusHandle,
    /// Somebody clicks elsewhere, also in another window.
    leaves: Option<Subscription>,
}

struct Writing {
    composer: Entity<Composer>,
    _changes: [Subscription; 2],
}

/// One of the notes, and what happens with it for as long as the hub does not have it.
struct Shown {
    post: Post,
    shots: Vec<Shot>,
    leaves: Option<State>,
}

/// Where a note goes, from the left and the top.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Spot {
    left: Pixels,
    top: Pixels,
    room: Size<Pixels>,
}

/// As many as fit in a pane. The newest one has a row to itself, as soon as there is more than one row, and all of the
/// pane where no other one fits.
fn spots(count: usize, room: Size<Pixels>, least: Size<Pixels>) -> Vec<Spot> {
    let inside = size(room.width - EDGE * 2., room.height - EDGE * 2.);
    let fit = |whole: Pixels, one: Pixels| (((whole + GAP) / (one + GAP)).floor() as usize).max(1);
    let (columns, rows) = (fit(inside.width, least.width), fit(inside.height, least.height));
    if count.min(columns * rows) <= 1 {
        return vec![Spot { left: px(0.), top: px(0.), room }; count.min(1)];
    }
    let mut in_rows = Vec::new();
    let mut left = count;
    if rows > 1 {
        in_rows.push(1);
        left -= 1;
    }
    while left > 0 && in_rows.len() < rows {
        in_rows.push(left.min(columns));
        left -= left.min(columns);
    }
    let share = |whole: Pixels, count: usize| (whole - GAP * (count - 1) as f32) / count as f32;
    let height = share(inside.height, in_rows.len());
    let row = |(row, count): (usize, usize)| {
        let width = share(inside.width, count);
        (0..count).map(move |column| Spot {
            left: EDGE + (width + GAP) * column as f32,
            top: EDGE + (height + GAP) * row as f32,
            room: size(width, height),
        })
    };
    in_rows.into_iter().enumerate().flat_map(row).collect()
}

impl WallWidget {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (notes, outbox, outcomes) = (Notes::of(cx), Outbox::of(cx), Outcomes::of(cx));
        cx.observe(&notes, |this, notes, cx| {
            this.seen.extend(notes.read(cx).all().iter().map(|note| note.id));
            cx.notify();
        })
        .detach();
        cx.observe(&outbox, |_, _, cx| cx.notify()).detach();
        cx.observe(&outcomes, |_, _, cx| cx.notify()).detach();
        Self {
            notes,
            outbox,
            outcomes,
            seen: HashSet::new(),
            shelf: Shelf::new(cx),
            room: Size::default(),
            leaf: Leaf::default(),
            writing: None,
            is_asked: false,
            field: cx.focus_handle(),
            leaves: None,
        }
    }

    pub fn has_notes(cx: &mut App) -> bool {
        !Notes::of(cx).read(cx).all().is_empty()
    }

    /// The view for a pane this large. None until the hub has answered.
    pub fn draw(this: &Entity<Self>, room: Size<Pixels>, cx: &mut App) -> Option<AnyElement> {
        this.read(cx).notes.read(cx).known()?;
        if this.read(cx).room != room {
            this.update(cx, |this, cx| {
                this.room = room;
                cx.notify();
            });
        }
        Some(this.clone().into_any_element())
    }

    /// What there is to do with it, for the menu of its widget.
    pub fn offers(this: &Entity<Self>) -> (Vec<Picked>, Rc<dyn Fn(usize, &mut App)>) {
        let this = this.clone();
        let options = vec![Picked::from("New note").icon(Icon::Add), Picked::from("Open Posts").icon(SIGN)];
        let act = move |index: usize, cx: &mut App| match index {
            0 => this.update(cx, |this, cx| {
                this.is_asked = true;
                cx.notify();
            }),
            _ => show_newest(cx),
        };
        (options, Rc::new(act))
    }

    fn all(&self, cx: &App) -> Vec<Shown> {
        let known = self.notes.read(cx).all();
        let leaving = self.outbox.read(cx).notes().filter(|leaving| {
            let id = leaving.draft.id;
            !self.seen.contains(&id) && known.iter().all(|note| note.id != id)
        });
        let leaving = leaving.map(|leaving| {
            let leaves = Some(leaving.state.clone()).filter(|state| !matches!(state, State::Arrived(_)));
            Shown { post: leaving.as_post(cx), shots: leaving.draft.shots.clone(), leaves }
        });
        let known = known.iter().map(|note| {
            let shots = note.photos.iter().cloned().map(Shot::Hub).collect();
            Shown { post: note.clone(), shots, leaves: None }
        });
        leaving.chain(known).collect()
    }

    fn write(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing.is_none() {
            let room = self.room.height - high(FRAME);
            let lines = (room / cx.style().metrics.reading.line).floor().max(1.) as usize;
            let composer = cx.new(|cx| Composer::for_widget(lines, window, cx));
            let changes = [
                cx.subscribe_in(&composer, window, |this, _, Wrote(draft), window, cx| {
                    this.outbox.update(cx, |outbox, cx| outbox.send(draft.clone(), cx));
                    this.leaf.begin();
                    this.close(window, cx);
                }),
                cx.subscribe_in(&composer, window, |this, _, _: &GoesOn, window, cx| this.close(window, cx)),
            ];
            self.writing = Some(Writing { composer, _changes: changes });
        }
        self.take_keys(window, cx);
        cx.notify();
    }

    /// A widget never takes the keys by itself.
    fn take_keys(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.activate_window();
        if let Some(writing) = &self.writing {
            writing.composer.update(cx, |composer, cx| composer.focus(window, cx));
        }
    }

    /// The words stay for the next time.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.writing = None;
        if self.field.contains_focused(window, cx) {
            window.blur(cx);
        }
        cx.notify();
    }

    fn turn(&mut self, count: usize, cx: &mut Context<Self>) {
        if self.leaf.turn(true, count) {
            cx.notify();
        }
    }

    /// Those that have room together, beginning with the one that is so far down.
    fn page(
        &self,
        notes: &[Shown],
        first: usize,
        pages: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let room = self.room;
        let notes = notes.get(first..).unwrap_or_default();
        let spots = spots(notes.len(), room, least());
        let more = notes.len() - spots.len();
        let last = spots.len().saturating_sub(1);
        let radius = if last == 0 { TILE_RADIUS } else { TILE_RADIUS - EDGE };
        let papers: Vec<AnyElement> = notes
            .iter()
            .zip(spots)
            .enumerate()
            .map(|(at, (note, spot))| {
                let this = cx.entity();
                let more = (at == last && more > 0).then(|| -> (usize, OnPress) {
                    let this = this.clone();
                    (more, Rc::new(move |_, cx| this.update(cx, |this, cx| this.turn(pages, cx))))
                });
                let adds = (at == 0).then(|| -> OnPress {
                    Rc::new(move |window, cx| this.update(cx, |this, cx| this.write(window, cx)))
                });
                let came = self.outcomes.read(cx).sign(note.post.id, cx);
                let foot = Foot { more, adds, came, ..Foot::default() };
                let place = div().absolute().left(spot.left).top(spot.top);
                place.child(self.one(note, spot.room, radius, foot, window, cx)).into_any_element()
            })
            .collect();
        div().relative().w(room.width).h(room.height).children(papers).into_any_element()
    }

    fn one(
        &self,
        note: &Shown,
        room: Size<Pixels>,
        radius: Pixels,
        foot: Foot,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let Shown { post, shots, leaves } = note;
        let id = post.id;
        let key = ("note", id.as_u64_pair().1);
        let focus = KeyboardFocus::of(&key.into(), window, cx);
        let style = cx.style();
        let place = Place { room, radius, from_afar: true };
        let paper = match leaves.as_ref().and_then(waits) {
            None => paper(post, shots, place, foot, &self.shelf, window, cx),
            // The page says why, and offers to try again.
            Some(words) => {
                let foot = |ink: Hsla, _: &mut App| {
                    let words = div()
                        .h(foot_high(place.room.width))
                        .truncate()
                        .text_caption(&style)
                        .text_color(ink)
                        .child(words);
                    words.into_any_element()
                };
                paper_with(post, shots, place, foot, &self.shelf, window, cx)
            }
        };
        let is_there = leaves.is_none();
        paper
            .id(key)
            .role(Role::Button)
            .aria_label(in_full(post, &ZonedDateTime::now(), region()))
            .rounded(radius)
            .cursor_pointer()
            .track_focus(&focus.handle)
            .on_click(move |_, _, cx| if is_there { alone::open(id, cx) } else { show_newest(cx) })
            .children(focus.ring(radius, &style))
            .into_any_element()
    }

    /// What it is for, while nobody has written anything.
    fn empty(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let new = cx.listener(|this, _: &ClickEvent, window, cx| this.write(window, cx));
        let tile = HomeTile::new("wall", "Wall. New note", new).child(tile_name("Wall", None, cx));
        let words = div().flex().items_center().gap(px(6.)).text_body(&style).child("New note");
        tile.child(
            div()
                .flex()
                .flex_1()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .child(tile_icon(Icon::Named("pin"), px(28.), cx))
                .child(words),
        )
        .into_any_element()
    }
}

/// How much a note needs at least.
fn least() -> Size<Pixels> {
    size(wide(LEAST.0), high(LEAST.1))
}

/// What happens with one that the hub does not have yet, unless that is over in a moment.
fn waits(state: &State) -> Option<&'static str> {
    match state {
        State::Waits => Some("Waiting for your hub"),
        State::Failed(_) => Some("Couldn't add this note"),
        State::Leaves(_) | State::Checks | State::Held | State::Arrived(_) => None,
    }
}

impl Render for WallWidget {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.is_asked) {
            cx.defer_in(window, Self::write);
        }
        if self.leaves.is_none() {
            self.leaves = Some(cx.on_focus_out(&self.field, window, |this, _, window, cx| {
                if this.writing.as_ref().is_some_and(|writing| writing.composer.read(cx).is_empty(cx)) {
                    this.close(window, cx);
                }
            }));
        }
        let whole = div().id("wall").group("wall").relative().w(self.room.width).h(self.room.height);
        if let Some(writing) = &self.writing {
            let paper = div()
                .id("new-note")
                .track_focus(&self.field)
                .size_full()
                .child(writing.composer.clone())
                .on_action(cx.listener(|this, _: &Escape, window, cx| this.close(window, cx)))
                // The mouse is for the words here, and doesn't move the widget.
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.take_keys(window, cx);
                    }),
                )
                .appears("new-note");
            return whole.child(paper);
        }
        let notes = self.all(cx);
        if notes.is_empty() {
            return whole.child(self.empty(cx));
        }
        let fit = spots(notes.len(), self.room, least()).len();
        let pages = notes.len().div_ceil(fit);
        let page = Turn::to("wall", self.leaf.at(pages), window, cx);
        let shown = page.draw(|at| self.page(&notes, at * fit, pages, window, cx));
        whole
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, cx| {
                if this.leaf.wheel(event, pages) {
                    cx.notify();
                }
            }))
            .child(shown)
            .children(self.leaf.dots("wall", pages, cx))
    }
}

/// What stands behind the colon of the key of the window for a new note.
pub const NEW_NOTE: &str = "new";

pub fn new_note_window() -> Thing {
    let key = format!("{}:{NEW_NOTE}", POSTS.id);
    Thing::new(key, "New note", SIGN, (560., 310.), |window, cx| cx.new(|cx| NewNote::new(window, cx)))
}

/// Lets somebody write a note in a small window, for places that have no field for it, such as a widget.
pub fn new_note(cx: &mut App) {
    show(new_note_window(), cx);
}

struct NewNote {
    composer: Entity<Composer>,
    _wrote: Subscription,
}

impl NewNote {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let composer = cx.new(|cx| Composer::for_note(window, cx));
        composer.update(cx, |composer, cx| composer.focus(window, cx));
        let wrote = cx.subscribe_in(&composer, window, |_, _, Wrote(draft), window, cx| {
            Outbox::of(cx).update(cx, |outbox, cx| outbox.send(draft.clone(), cx));
            InTab::here(window, cx).close(window, cx);
        });
        Self { composer, _wrote: wrote }
    }
}

impl Render for NewNote {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = div().id("new-note").size_full().scrolls().px(px(16.)).pb(px(16.)).child(self.composer.clone());
        screen(Toolbar::new("New note"), body, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(count: usize, width: f32, height: f32) -> Vec<(f32, f32, f32, f32)> {
        let spots = spots(count, size(px(width), px(height)), size(px(140.), px(128.)));
        let numbers = |spot: Spot| (spot.left.into(), spot.top.into(), spot.room.width.into(), spot.room.height.into());
        spots.into_iter().map(numbers).collect()
    }

    #[test]
    fn the_newest_note_is_the_largest() {
        assert_eq!(all(1, 164., 164.), [(0., 0., 164., 164.)], "one alone fills the pane");
        assert_eq!(all(5, 164., 164.), [(0., 0., 164., 164.)], "and so does the only one that fits");
        assert_eq!(all(3, 342., 164.), [(10., 10., 157., 144.), (175., 10., 157., 144.)]);
        assert_eq!(all(2, 342., 342.), [(10., 10., 322., 157.), (10., 175., 322., 157.)]);
        assert_eq!(all(3, 342., 342.), [(10., 10., 322., 157.), (10., 175., 157., 157.), (175., 175., 157., 157.)]);
        assert!(all(0, 342., 342.).is_empty());
    }
}
