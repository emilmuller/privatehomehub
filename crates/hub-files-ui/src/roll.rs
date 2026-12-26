//! The photos that somebody looks at one after the other. The page they come from and the window with one of them share
//! them, so that each knows what happens in the other: the page goes along when somebody turns to the next one, and what is
//! new on the page, or no longer there, is so in the window as well.

use std::sync::Arc;

use gpui_kit::{Context, EventEmitter};
use hub_client::protocol::WallPhoto;
use uuid::Uuid;

pub struct Roll {
    photos: Arc<Vec<WallPhoto>>,
    /// Those that somebody deleted there, and where they were, because they may want them back.
    gone: Vec<(usize, WallPhoto)>,
}

/// Another one is in view.
pub struct Turned(pub Uuid);

impl EventEmitter<Turned> for Roll {}

impl Roll {
    pub fn new(photos: Arc<Vec<WallPhoto>>) -> Self {
        Self { photos, gone: Vec::new() }
    }

    pub fn photos(&self) -> &Arc<Vec<WallPhoto>> {
        &self.photos
    }

    pub fn index_of(&self, photo: Uuid) -> Option<usize> {
        self.photos.iter().position(|other| other.id == photo)
    }

    pub fn change(&mut self, photos: Arc<Vec<WallPhoto>>, cx: &mut Context<Self>) {
        if !Arc::ptr_eq(&self.photos, &photos) {
            self.photos = photos;
            cx.notify();
        }
    }

    pub fn take_out(&mut self, photo: Uuid, cx: &mut Context<Self>) {
        if let Some(at) = self.index_of(photo) {
            self.gone.push((at, Arc::make_mut(&mut self.photos).remove(at)));
            cx.notify();
        }
    }

    pub fn put_back(&mut self, photo: Uuid, cx: &mut Context<Self>) {
        let Some(at) = self.gone.iter().position(|(_, gone)| gone.id == photo) else { return };
        let (at, photo) = self.gone.remove(at);
        // The page may have heard of it before.
        if self.index_of(photo.id).is_none() {
            let photos = Arc::make_mut(&mut self.photos);
            photos.insert(at.min(photos.len()), photo);
            cx.notify();
        }
    }
}

/// Where to go on after the photos have changed: with the same one, or if it is gone with the next one that is left, or
/// else the one before. `None` if there is none of them any more.
pub fn go_on(before: &[WallPhoto], index: usize, now: &[WallPhoto]) -> Option<usize> {
    let find = |photo: &WallPhoto| now.iter().position(|other| other.id == photo.id);
    before[index..].iter().find_map(find).or_else(|| before[..index].iter().rev().find_map(find))
}
