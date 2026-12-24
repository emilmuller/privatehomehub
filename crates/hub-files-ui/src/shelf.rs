use std::sync::Arc;

use gpui_kit::{AnyElement, App, Context, Entity, Pixels, Window};
use hub_app::show;
use hub_client::protocol::{Person, WallPhoto};
use uuid::Uuid;

use crate::{
    cover::{follow, photo},
    mosaic::{Room, mosaic, shot_in},
    pictures::Pictures,
    shot::Shot,
    viewer::Viewer,
};

/// Photos between the things of another screen, such as the days of the calendar.
pub struct Shelf(Entity<Pictures>);

impl Shelf {
    /// The view is drawn again when a picture arrives.
    pub fn new<V: 'static>(cx: &mut Context<V>) -> Self {
        Self(follow(cx))
    }

    /// Draws several photos as wide as there is room, in rows. `on_click` says which one was meant.
    pub fn mosaic(
        &self,
        shots: &[Shot],
        room: Room,
        on_click: impl Fn(usize, &mut Window, &mut App) + Clone + 'static,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        mosaic(shots, room, &self.0, on_click, window, cx)
    }

    /// One that may still be on this computer, filling whatever it is put in, which has to be `relative`.
    pub fn shot(&self, it: &Shot, large: bool, radius: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
        shot_in(it, large, radius, &self.0, window, cx)
    }

    /// Fills whatever it is put in, which has to be `relative`. `large` is for more than about 500 pixels.
    pub fn photo(&self, it: &WallPhoto, large: bool, radius: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
        photo(it, large, radius, 1., &self.0, window, cx)
    }
}

/// Opens photos in a window of their own, beginning with one of them.
pub fn show_photos(photos: Vec<WallPhoto>, first: Uuid, people: Vec<Person>, cx: &mut App) {
    let index = photos.iter().position(|photo| photo.id == first).unwrap_or(0);
    if let Some(thing) = Viewer::apart(Arc::new(photos), index, people) {
        show(thing, cx);
    }
}
