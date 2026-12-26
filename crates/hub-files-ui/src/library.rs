//! All photos somebody can see, kept while the app runs. The first ones are there at once, and later only what is new
//! comes from the hub.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Global};
use hub_app::{Account, Loaded, failure, on_change, online};
use hub_client::protocol::{Photos, WallPhoto};
use uuid::Uuid;

use crate::pictures::Pictures;

/// Fills a few windows.
const FIRST: u32 = 1000;

pub struct Library {
    user: Uuid,
    /// The newest first.
    pub photos: Loaded<Arc<Vec<WallPhoto>>>,
    cursor: Option<String>,
    loading: bool,
    outdated: bool,
}

struct Shared(Entity<Library>);
impl Global for Shared {}

impl Library {
    /// The photos of whoever is signed in.
    pub fn of(cx: &mut App) -> Entity<Self> {
        let user = cx.global::<Account>().me.user_id;
        if let Some(Shared(library)) = cx.try_global::<Shared>()
            && library.read(cx).user == user
        {
            return library.clone();
        }
        let library = cx.new(|cx| {
            let mut this = Self { user, photos: Loaded::Loading, cursor: None, loading: false, outdated: false };
            this.load(cx);
            on_change(cx, &["files"], |this: &mut Self, cx| this.load(cx));
            this
        });
        cx.set_global(Shared(library.clone()));
        library
    }

    /// While somebody adds a thousand photos this is asked for all the time, so it takes one round after the other, with
    /// a pause in between.
    fn load(&mut self, cx: &mut Context<Self>) {
        const PAUSE: Duration = Duration::from_millis(400);
        self.outdated = true;
        if self.loading {
            return;
        }
        self.loading = true;
        cx.spawn(async move |this, cx| {
            while this.update(cx, |this, _| std::mem::take(&mut this.outdated)).unwrap_or(false) {
                let ask = |this: &mut Self, cx: &mut Context<Self>| {
                    let (session, cursor) = (Account::session(cx), this.cursor.clone());
                    let first = this.photos.ready().is_none().then_some(FIRST);
                    online(cx, async move { session.photos_since(cursor.as_deref(), first).await })
                };
                let Ok(answer) = this.update(cx, ask) else { return };
                let answer = answer.await;
                let more = this.update(cx, |this, cx| {
                    match answer {
                        Ok(photos) => {
                            this.outdated |= photos.cursor.is_none();
                            this.take(photos, cx);
                        }
                        Err(error) => {
                            if this.photos.ready().is_none() {
                                this.photos = Loaded::Failed(failure(&error, cx));
                                cx.notify();
                            }
                        }
                    }
                    this.cursor.is_none() && this.outdated
                });
                if !more.unwrap_or(false) {
                    cx.background_executor().timer(PAUSE).await;
                }
            }
            let _ = this.update(cx, |this, _| this.loading = false);
        })
        .detach();
    }

    fn take(&mut self, new: Photos, cx: &mut Context<Self>) {
        let begins = new.cursor.is_none();
        if let Some(old) = self.photos.ready().filter(|_| !begins) {
            let new: HashMap<Uuid, &WallPhoto> = new.photos.iter().map(|photo| (photo.id, photo)).collect();
            let looks = |photo: &WallPhoto| (photo.width, photo.height, photo.glimpse.clone());
            // Somebody turned or cropped them.
            let different = |old: &&WallPhoto| {
                new.get(&old.id)
                    .is_some_and(|new| new.glimpse.is_some() && old.glimpse.is_some() && looks(new) != looks(old))
            };
            let different: Vec<Uuid> = old.iter().filter(different).map(|photo| photo.id).collect();
            if !different.is_empty() {
                let pictures = Pictures::of(cx);
                pictures.update(cx, |pictures, cx| different.into_iter().for_each(|id| pictures.renew(id, cx)));
            }
        }
        let photos = match self.photos.ready() {
            Some(old) if !new.complete && !begins => merge(old, new.photos, &new.gone),
            _ => new.photos,
        };
        self.cursor = new.cursor;
        if self.photos.ready().is_none_or(|old| **old != photos) {
            self.photos = Loaded::Ready(Arc::new(photos));
            cx.notify();
        }
    }
}

/// Both are sorted already.
fn merge(old: &[WallPhoto], new: Vec<WallPhoto>, gone: &[Uuid]) -> Vec<WallPhoto> {
    let outdated: HashSet<Uuid> = new.iter().map(|photo| photo.id).chain(gone.iter().copied()).collect();
    let mut all = Vec::with_capacity(old.len() + new.len());
    let mut new = new.into_iter().peekable();
    for photo in old.iter().filter(|photo| !outdated.contains(&photo.id)) {
        let place = (photo.taken_at, photo.id);
        while let Some(newer) = new.next_if(|new| (new.taken_at, new.id) > place) {
            all.push(newer);
        }
        all.push(photo.clone());
    }
    all.extend(new);
    all
}

#[cfg(test)]
mod tests {
    use hub_client::protocol::Audience;
    use jiff::Timestamp;

    use super::*;

    fn photo(id: u128, taken: i64) -> WallPhoto {
        WallPhoto {
            id: Uuid::from_u128(id),
            space: Audience::Home,
            video: false,
            seconds: None,
            width: None,
            height: None,
            taken_at: Timestamp::from_second(taken).unwrap(),
            glimpse: None,
            moves: false,
            alike: 0,
            away: false,
            within: None,
            focus: None,
        }
    }

    #[test]
    fn new_changed_and_deleted_photos_find_their_place() {
        let old = [photo(1, 90), photo(2, 80), photo(3, 70), photo(4, 60)];
        // One from before, one that is the newest, one that was taken at another time, and one is gone.
        let new = vec![photo(6, 95), photo(2, 65), photo(5, 10)];
        let all = merge(&old, new, &[Uuid::from_u128(1), Uuid::from_u128(77)]);
        let order: Vec<u128> = all.iter().map(|photo| photo.id.as_u128()).collect();
        assert_eq!(order, [6, 3, 2, 4, 5]);
    }
}
