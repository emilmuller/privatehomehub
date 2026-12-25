//! All photos of something, such as a day in the calendar, in a window beside what was clicked.

use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{App, Bounds, Context, Entity, ScrollHandle, SharedString, Window, div, point, px, size};
use hub_app::{Loaded, on_change, words::many};
use hub_client::{
    Error, Session,
    protocol::{Person, WallPhoto},
};
use hub_ui::{ActiveStyle, Button, Icon, Scrolls, StyledText, close_dialog, dialog_room, open_one_beside};
use jiff::tz::TimeZone;

use crate::{
    cover::follow,
    photos::show_only,
    pictures::Pictures,
    shelf::show_photos,
    tile::plain_tile,
    wall::{GAP, Wall, What},
};

const WIDTH: f32 = 660.;
/// Rows are about this high.
const ROW: f32 = 126.;
/// More than this scrolls.
const MOST: f32 = 540.;
/// Room for the bar that shows how far down somebody is.
const BAR: f32 = 16.;

struct Together {
    name: SharedString,
    photos: Loaded<Arc<Vec<WallPhoto>>>,
    people: Vec<Person>,
    pictures: Entity<Pictures>,
    scroll: ScrollHandle,
}

/// Shows all of `photos` at once. `name` says what they have in common, and `again` asks for them when photos have
/// changed.
pub fn show_together<F: Future<Output = Result<Vec<WallPhoto>, Error>> + Send + 'static>(
    name: impl Into<SharedString>,
    photos: Vec<WallPhoto>,
    people: Vec<Person>,
    again: impl Fn(Session) -> F + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let name = name.into();
    let title = name.clone();
    let make = move |cx: &mut Context<Together>| {
        let call = move |session| {
            let photos = again(session);
            async move { photos.await.map(Arc::new) }
        };
        let fetch = Loaded::fetcher(|this: &mut Together| &mut this.photos, call);
        on_change(cx, &["files"], move |_, cx| fetch(cx));
        let photos = Loaded::Ready(Arc::new(photos));
        Together { name, photos, people, pictures: follow(cx), scroll: ScrollHandle::new() }
    };
    open_one_beside(format!("photos of {title}"), title, px(WIDTH), |_, cx| cx.new(make), window, cx);
}

/// Such as `12 photos, 1 video`.
fn count(photos: &[WallPhoto]) -> String {
    let videos = photos.iter().filter(|photo| photo.video).count();
    let words = [(photos.len() - videos, "photo", "photos"), (videos, "video", "videos")];
    let words = words.into_iter().filter(|(count, ..)| *count > 0).map(|(count, one, more)| many(count, one, more));
    words.collect::<Vec<_>>().join(", ")
}

impl Render for Together {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let photos = self.photos.ready().cloned().unwrap_or_default();
        let room = dialog_room(window, cx);
        let wall = Wall::new(&photos, room.width.as_f32(), ROW, false, &TimeZone::UTC);
        let height = (wall.height - GAP).clamp(0., MOST.min(room.height.as_f32()));
        let top = -self.scroll.offset().y.as_f32();
        let mut tiles = Vec::new();
        // What is about to come into view is there already.
        for strip in wall.between(top - height / 2., top + height * 1.5) {
            let What::Photos(cells) = &strip.what else { continue };
            for cell in cells {
                let photo = &photos[cell.index];
                let at = point(px(cell.left), px(strip.top));
                let place = Bounds::new(at, size(px(cell.width), px(strip.height - GAP)));
                let (id, all, people) = (photo.id, photos.clone(), self.people.clone());
                let open = move |_: &mut Window, cx: &mut App| show_photos(all.to_vec(), id, people.clone(), cx);
                tiles.push(plain_tile(photo, place, &self.pictures, open, window, cx));
            }
        }
        let (name, all) = (self.name.clone(), photos.clone());
        let to_photos = Button::new("photos", "Show in Photos").icon(Icon::Photos).on_click(move |_, window, cx| {
            show_only(name.clone(), Arc::new(all.iter().map(|photo| photo.id).collect()), cx);
            close_dialog(window, cx);
        });
        let words = if photos.is_empty() { "No photos".into() } else { count(&photos) };
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .id("photos-together")
                    .h(px(height))
                    // The bar is beside the photos and not on them.
                    .mr(px(-BAR))
                    .scrolls()
                    .track_scroll(&self.scroll)
                    .child(div().relative().w(room.width).h(px((wall.height - GAP).max(0.))).children(tiles)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_body(&style).text_color(style.colors.text_secondary).child(words))
                    .when(!photos.is_empty(), |this| this.child(to_photos)),
            )
    }
}
