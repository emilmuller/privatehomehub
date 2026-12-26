//! The wall in the widget and on Home: whole notes, as large as there is room, so that they can be read from a few steps
//! away. The newest one is the largest.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Context, Entity, Pixels, Role, Size, Subscription, Window, div, px, size};
use hub_app::{InTab, Thing, show};
use hub_client::protocol::Post;
use hub_files_ui::{Shelf, Shot};
use hub_ui::{
    ActiveStyle, Button, HomeTile, Icon, KeyboardFocus, Kind, Scrolls, StyledText, TILE_RADIUS, Toolbar, high, region,
    screen, tile_icon, tile_name, wide,
};
use hub_views::notes::in_full;
use jiff::ZonedDateTime;

use crate::{
    POSTS, SIGN, alone,
    composer::{Composer, Wrote},
    note::{Foot, Place, paper},
    notes::Notes,
    outbox::Outbox,
};

/// Between several notes, and from them to the edges.
const GAP: Pixels = px(8.);
const EDGE: Pixels = px(10.);
/// How much a note needs at least to be read, for [`wide`] and [`high`].
const LEAST: (f32, f32) = (140., 128.);

/// What a view has that shows the wall in a pane.
pub struct WallWidget {
    notes: Entity<Notes>,
    shelf: Shelf,
    _change: Subscription,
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
    /// The view is drawn again when something on the wall changes.
    pub fn new<V: 'static>(cx: &mut Context<V>) -> Self {
        let notes = Notes::of(cx);
        let change = cx.observe(&notes, |_, _, cx| cx.notify());
        Self { notes, shelf: Shelf::new(cx), _change: change }
    }

    pub fn has_notes(cx: &mut App) -> bool {
        !Notes::of(cx).read(cx).all().is_empty()
    }

    /// None until the hub has answered.
    pub fn draw(&self, room: Size<Pixels>, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
        let notes = self.notes.read(cx).known()?.to_vec();
        if notes.is_empty() {
            return Some(empty(cx));
        }
        let spots = spots(notes.len(), room, size(wide(LEAST.0), high(LEAST.1)));
        let more = notes.len() - spots.len();
        let last = spots.len() - 1;
        let radius = if last == 0 { TILE_RADIUS } else { TILE_RADIUS - EDGE };
        let papers: Vec<AnyElement> = notes
            .iter()
            .zip(spots)
            .enumerate()
            .map(|(at, (note, spot))| {
                let foot = Foot { more: if at == last { more } else { 0 }, adds: at == 0, offer: None };
                let place = div().absolute().left(spot.left).top(spot.top);
                place.child(self.one(note, spot.room, radius, foot, window, cx)).into_any_element()
            })
            .collect();
        Some(div().relative().w(room.width).h(room.height).children(papers).into_any_element())
    }

    fn one(
        &self,
        note: &Post,
        room: Size<Pixels>,
        radius: Pixels,
        foot: Foot,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let (id, shots) = (note.id, note.photos.iter().cloned().map(Shot::Hub).collect::<Vec<_>>());
        let key = ("note", id.as_u64_pair().1);
        let focus = KeyboardFocus::of(&key.into(), window, cx);
        let style = cx.style();
        paper(note, &shots, Place { room, radius, from_afar: true }, foot, &self.shelf, window, cx)
            .id(key)
            .role(Role::Button)
            .aria_label(in_full(note, &ZonedDateTime::now(), region()))
            .rounded(radius)
            .cursor_pointer()
            .track_focus(&focus.handle)
            .on_click(move |_, _, cx| alone::open(id, cx))
            .children(focus.ring(radius, &style))
            .into_any_element()
    }
}

/// What it is for, while nobody has written anything.
fn empty(cx: &mut App) -> AnyElement {
    let style = cx.style();
    let new = |_: &ClickEvent, _: &mut Window, cx: &mut App| new_note(cx);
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

/// The button in the corner of a note that adds another one.
pub fn add_button() -> Button {
    Button::icon_only("new-note", Icon::Add, "New note").small().kind(Kind::Subtle).on_click(|_, _, cx| {
        cx.stop_propagation();
        new_note(cx);
    })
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
