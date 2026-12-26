use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, EntityId, ObjectFit, Pixels, Window, div, img, px};
use hub_app::{Account, OtherHomes, did_not_work, online, show};
use hub_client::protocol::{PreviewSize, WallPhoto};
use hub_ui::{ActiveStyle, Icon};
use uuid::Uuid;

use crate::{
    cover::{photo, with_missing},
    mosaic::{Room, mosaic, shot_in},
    pictures::{Pictures, take},
    shot::Shot,
    viewer::Viewer,
};

/// Photos between the things of another screen, such as the days of the calendar.
pub struct Shelf {
    pictures: Entity<Pictures>,
    /// The view that has it.
    view: EntityId,
}

impl Shelf {
    /// The view is drawn again when a picture arrives that it shows.
    pub fn new<V: 'static>(cx: &mut Context<V>) -> Self {
        Self { pictures: with_missing(cx), view: cx.entity_id() }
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
        mosaic(shots, room, &self.pictures, on_click, window, cx)
    }

    /// One that may still be on this computer, filling whatever it is put in, which has to be `relative`.
    pub fn shot(&self, it: &Shot, large: bool, radius: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
        shot_in(it, large, radius, &self.pictures, window, cx)
    }

    /// Fills whatever it is put in, which has to be `relative`. `large` is for more than about 500 pixels.
    pub fn photo(&self, it: &WallPhoto, large: bool, radius: Pixels, window: &mut Window, cx: &mut App) -> AnyElement {
        photo(it, large, radius, &self.pictures, window, cx)
    }

    /// What to say about photos from another home if some of them don't come because its hub is offline.
    pub fn unavailable(&self, photos: &[WallPhoto], home: &str, cx: &mut App) -> Option<String> {
        unavailable(photos, home, &self.pictures, cx)
    }

    /// A small square of a photo of which only the id is known. The icon stands there until the picture arrives.
    pub fn square(&self, id: Uuid, side: Pixels, icon: Icon, cx: &mut App) -> AnyElement {
        self.tile(id, side, px(6.), icon, cx)
    }

    pub fn tile(&self, id: Uuid, side: Pixels, radius: Pixels, icon: Icon, cx: &mut App) -> AnyElement {
        let small = |pictures: &mut Pictures, cx: &mut Context<Pictures>| pictures.get(id, PreviewSize::Small, cx);
        let picture = take(&self.pictures, id, self.view, cx, small);
        let square = div().flex_none().flex().items_center().justify_center().size(side).rounded(radius);
        match picture {
            Some(picture) => square
                .child(img(picture.image).size_full().rounded(radius).object_fit(ObjectFit::Cover))
                .into_any_element(),
            None => square.child(icon.size(px(16.)).text_color(cx.style().colors.text_secondary)).into_any_element(),
        }
    }
}

/// For a view that has its pictures from [`with_missing`].
pub(crate) fn unavailable(
    photos: &[WallPhoto],
    home: &str,
    pictures: &Entity<Pictures>,
    cx: &mut App,
) -> Option<String> {
    let is_so = OtherHomes::is_offline(home, cx)
        && pictures.aside(cx, |pictures, _| {
            photos.iter().any(|photo| {
                pictures.absent(photo.id).is_some() && pictures.kept(photo.id, PreviewSize::Small).is_none()
            })
        });
    is_so.then(|| format!("{home} is offline. Some photos aren't available until it's back online."))
}

/// Opens photos in a window of their own, beginning with one of them.
pub fn show_photos(photos: Vec<WallPhoto>, first: Uuid, cx: &mut App) {
    let index = photos.iter().position(|photo| photo.id == first).unwrap_or(0);
    if let Some(thing) = Viewer::apart(Arc::new(photos), index) {
        show(thing, cx);
    }
}

/// The same for one photo that is known by its id.
pub fn show_photo(photo: Uuid, cx: &mut App) {
    let session = Account::session(cx);
    let answer = online(cx, async move { session.file(photo).await });
    cx.spawn(async move |cx| {
        let answer = answer.await;
        cx.update(|cx| match answer {
            Ok(file) => show_photos(WallPhoto::of(&file).into_iter().collect(), photo, cx),
            Err(error) => did_not_work("Couldn't open the photo.", &error, cx),
        });
    })
    .detach();
}
