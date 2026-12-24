//! Photos between other things, in rows without gaps at the end, such as in a post or in the words of the AI.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Entity, Pixels, Role, Window, black, div, px, white};
use hub_app::words;
use hub_client::protocol::WallPhoto;
use hub_ui::{ActiveStyle, Icon, StyledText};

use crate::{
    cover::{filling, photo},
    pictures::Pictures,
    shot::Shot,
};

const GAP: f32 = 4.;

/// How much the photos matter where they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Room {
    /// They stand among other things, and many of them are in view at once.
    Little,
    /// They are what it is about, so they fill the whole width.
    Much,
}

impl Room {
    /// How many photos are in view. The last one leads to the others.
    fn most(self) -> usize {
        match self {
            Self::Little => 9,
            Self::Much => 5,
        }
    }

    /// Rows are at least this many times as wide as they are high.
    fn least(self) -> f32 {
        match self {
            Self::Little => 2.4,
            Self::Much => 1.5,
        }
    }

    fn radius(self) -> Pixels {
        match self {
            Self::Little => px(10.),
            Self::Much => px(6.),
        }
    }

    /// Photos in each row. No photo is ever left over in the last one.
    fn rows(self, count: usize) -> Vec<usize> {
        let in_a_row = if count <= 4 { 2 } else { 3 };
        let rows = if count <= 3 { usize::from(count > 0) } else { count.div_ceil(in_a_row) };
        let mut rows: Vec<usize> = (0..rows).map(|row| count / rows + usize::from(row < count % rows)).collect();
        if self == Self::Much {
            // The first ones are the largest.
            rows.reverse();
        }
        rows
    }
}

/// How wide a photo is compared to its height. Very long ones are cut.
fn shape(shot: &Shot) -> f32 {
    shot.shape().clamp(0.6, 2.2)
}

/// Draws photos as wide as there is room. `on_click` says which one was meant.
pub fn mosaic(
    shots: &[Shot],
    room: Room,
    pictures: &Entity<Pictures>,
    on_click: impl Fn(usize, &mut Window, &mut App) + Clone + 'static,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let shown = shots.len().min(room.most());
    let more = shots.len() - shown;
    let mut index = 0;
    let mut lines = Vec::new();
    for count in room.rows(shown) {
        let row = &shots[index..index + count];
        let width: f32 = row.iter().map(shape).sum();
        let mut cells = Vec::new();
        for shot in row {
            let more = if index + 1 == shown { more } else { 0 };
            let (at, on_click) = (index, on_click.clone());
            let is_large = count < 3 || room == Room::Much;
            let cell = cell(shot, more, is_large, room.radius(), pictures, window, cx)
                .id(("photo", at))
                .role(Role::Button)
                .aria_label(shot.in_words())
                .cursor_pointer()
                .on_click(move |_, window, cx| on_click(at, window, cx));
            cells.push(cell);
            index += 1;
        }
        let line = div().flex().gap(px(GAP)).children(cells);
        lines.push(match (shots.len(), room) {
            // One alone is not larger than it has to be.
            (1, Room::Little) => line.h(px(320.)).w(px(320. * width)).max_w_full(),
            (1, Room::Much) => line.w_full().aspect_ratio(width.max(0.85)),
            _ => line.w_full().aspect_ratio(width.max(room.least())),
        });
    }
    div().flex().flex_col().w_full().gap(px(GAP)).children(lines).into_any_element()
}

/// One of them. `more` is how many there are after it that are not in view.
fn cell(
    shot: &Shot,
    more: usize,
    is_large: bool,
    radius: Pixels,
    pictures: &Entity<Pictures>,
    window: &mut Window,
    cx: &mut App,
) -> gpui_kit::Div {
    let style = cx.style();
    let sign = |icon: Icon, words: Option<String>| {
        div()
            .absolute()
            .left(px(8.))
            .bottom(px(8.))
            .flex()
            .items_center()
            .gap(px(5.))
            .h(px(24.))
            .px(px(7.))
            .rounded_full()
            .bg(black().opacity(0.55))
            .text_caption(&style)
            .text_color(white())
            .child(icon.size(px(12.)).plain().text_color(white()))
            .children(words)
    };
    let picture = shot_in(shot, is_large, radius, pictures, window, cx);
    let is_video = more == 0 && shot.is_video();
    div()
        .relative()
        .h_full()
        .flex_basis(px(0.))
        .flex_grow(shape(shot))
        .min_w_0()
        .rounded(radius)
        .overflow_hidden()
        .bg(style.colors.subtle_hover)
        .child(picture)
        .when(is_video, |this| this.child(sign(Icon::Play, shot.seconds().map(words::length))))
        .when(more > 0, |this| {
            this.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(radius)
                    .bg(black().opacity(0.5))
                    .child(div().heading(&style, px(24.)).text_color(white()).child(format!("+{more}"))),
            )
        })
}

/// One of them, filling whatever it is put in, which has to be `relative`.
pub(crate) fn shot_in(
    shot: &Shot,
    is_large: bool,
    radius: Pixels,
    pictures: &Entity<Pictures>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let here = match shot {
        Shot::Hub(it) => return photo(it, is_large, radius, 1., pictures, window, cx),
        Shot::Here(here) => here,
    };
    if let Some(picture) = &here.picture {
        return filling(picture.clone(), radius, 1.).into_any_element();
    }
    // Not every computer can open every video.
    let icon = if here.is_video { Icon::Video } else { Icon::Photos };
    let name = div().max_w_full().px(px(8.)).truncate().text_caption(&cx.style()).child(here.source.name());
    let inside = div().absolute().inset_0().flex().flex_col().items_center().justify_center().gap(px(6.));
    inside.child(icon.size(px(24.))).child(name).into_any_element()
}

/// Photos that the hub has, which open in a window of their own.
pub(crate) fn open_photos(
    photos: &[WallPhoto],
    room: Room,
    pictures: &Entity<Pictures>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let shots: Vec<Shot> = photos.iter().cloned().map(Shot::Hub).collect();
    let all: std::rc::Rc<[WallPhoto]> = photos.into();
    mosaic(
        &shots,
        room,
        pictures,
        move |at, _, cx| crate::show_photos(all.to_vec(), all[at].id, Vec::new(), cx),
        window,
        cx,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_photo_is_left_alone() {
        let of = |count| Room::Little.rows(count);
        assert!(of(0).is_empty());
        assert_eq!((of(1), of(3), of(4), of(5)), (vec![1], vec![3], vec![2, 2], vec![3, 2]));
        assert_eq!((of(7), of(9)), (vec![3, 2, 2], vec![3, 3, 3]));
        assert_eq!(Room::Much.rows(5), [2, 3]);
    }
}
