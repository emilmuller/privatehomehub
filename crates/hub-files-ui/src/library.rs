//! All photos somebody can see, kept while the app runs. The first ones are there at once, and later only what is new
//! comes from the hub.

use std::{collections::HashMap, sync::Arc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Global, Task};
use hub_app::{Account, Loaded, Turns, failure, on_change, online};
use hub_client::protocol::{Photos, WallPhoto};
use hub_views::photos::merge;
use uuid::Uuid;

use crate::pictures::Pictures;

/// Fills a few windows.
const FIRST: u32 = 1000;

pub struct Library {
    user: Uuid,
    /// The newest first.
    pub photos: Loaded<Arc<Vec<WallPhoto>>>,
    cursor: Option<String>,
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
            let turns = Turns::new(Self::fetch);
            turns.take(cx);
            on_change(cx, &["files"], move |_, cx| turns.take(cx));
            Self { user, photos: Loaded::Loading, cursor: None }
        });
        cx.set_global(Shared(library.clone()));
        library
    }

    /// While somebody adds a thousand photos this is asked for all the time, so there is a pause after every round.
    fn fetch(&mut self, cx: &mut Context<Self>) -> Task<()> {
        const PAUSE: Duration = Duration::from_millis(400);
        cx.spawn(async move |this, cx| {
            loop {
                let ask = |this: &mut Self, cx: &mut Context<Self>| {
                    let (session, cursor) = (Account::session(cx), this.cursor.clone());
                    let first = this.photos.ready().is_none().then_some(FIRST);
                    online(cx, async move { session.photos_since(cursor.as_deref(), first).await })
                };
                let Ok(answer) = this.update(cx, ask) else { return };
                let answer = answer.await;
                let has_more = this.update(cx, |this, cx| match answer {
                    // The rest comes right after the first ones.
                    Ok(photos) => {
                        this.take(photos, cx);
                        this.cursor.is_none()
                    }
                    Err(error) => {
                        if this.photos.ready().is_none() {
                            this.photos = Loaded::Failed(failure(&error, cx));
                            cx.notify();
                        }
                        false
                    }
                });
                if !has_more.unwrap_or(false) {
                    break;
                }
            }
            cx.background_executor().timer(PAUSE).await;
        })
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
