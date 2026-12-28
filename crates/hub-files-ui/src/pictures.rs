//! Previews on their way from the hub to the screen.
//!
//! They are kept in memory only. Several people may use this computer, so nothing of what they look at stays on its
//! disk, and nothing survives a change of user.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, EntityId, EventEmitter, Global, RenderImage, SharedString, Task};
use hub_app::{Account, AskHub, open, words};
use hub_client::{
    Error,
    protocol::{File, PreviewSize, WallPhoto},
};
use hub_tasks::Instant;
use hub_ui::{for_screen, is_text, read_picture};
use image::{RgbaImage, imageops::FilterType};
use uuid::Uuid;

use crate::{moving::Movement, text::show_text};

/// At the same time. More would only make the ones in view wait for each other.
const LOADING: usize = 8;
/// In bytes, for everything not in view. A small preview takes about a megabyte, a large one eight. A page never gives back
/// what it had once, and a phone has little of it.
const ROOM: usize = if cfg!(target_family = "wasm") { 120 << 20 } else { 400 << 20 };
/// How many of the blurs that stand in for a picture. Together they are about as large as seventy small previews.
const GLIMPSES: usize = 2000;
/// Before asking again for a preview the hub could not give, such as while it gets its files back from a backup.
const PAUSE: Duration = Duration::from_secs(4);

type Key = (Uuid, PreviewSize);

/// What happened to a photo.
pub enum PictureEvent {
    /// It looks different, because a picture of it arrived or moves.
    Changed(Uuid),
    /// Not even a small picture of it can be had, or now one can.
    Missing(Uuid),
}

#[derive(Clone)]
pub struct Picture {
    pub image: Arc<RenderImage>,
    /// For fading in.
    pub since: Instant,
}

struct Kept {
    picture: Picture,
    bytes: usize,
    used: u64,
}

/// The pictures of whoever is signed in.
pub struct Pictures {
    user: Uuid,
    kept: HashMap<Key, Kept>,
    /// And when each was last drawn.
    glimpses: HashMap<Uuid, (Arc<RenderImage>, u64)>,
    /// The last one is wanted most, because it came into view last.
    wanted: Vec<Key>,
    loading: HashSet<Key>,
    failed: HashSet<Key>,
    /// Why there is not even a small picture of a photo.
    absent: HashMap<Uuid, SharedString>,
    /// The views that show a photo.
    shown_by: HashMap<Uuid, Vec<EntityId>>,
    bytes: usize,
    clock: u64,
    pub(crate) movement: Option<Movement>,
    /// The photo that somebody looks at closely, and what waits until they have done so for a moment.
    close: Option<(Uuid, Task<()>)>,
}

struct Shared(Entity<Pictures>);

impl Global for Shared {}

impl EventEmitter<PictureEvent> for Pictures {}

/// Takes what there is of a photo, for a view that shows it. When that changes, only the views that show this photo are drawn
/// again. There may be hundreds of others beside them.
pub fn take<R>(
    pictures: &Entity<Pictures>,
    photo: Uuid,
    view: EntityId,
    cx: &mut App,
    take: impl FnOnce(&mut Pictures, &mut Context<Pictures>) -> R,
) -> R {
    pictures.aside(cx, |pictures, cx| {
        let shown_by = pictures.shown_by.entry(photo).or_default();
        if !shown_by.contains(&view) {
            shown_by.push(view);
        }
        take(pictures, cx)
    })
}

impl Pictures {
    /// To draw photos, use what is in [`cover`](crate::cover) or [`take`]. Whoever wants to know more about them can observe
    /// it, but then hears of all photos.
    pub fn of(cx: &mut App) -> Entity<Self> {
        let user = cx.global::<Account>().me.user_id;
        if let Some(Shared(pictures)) = cx.try_global::<Shared>()
            && pictures.read(cx).user == user
        {
            return pictures.clone();
        }
        let pictures = cx.new(|_| Self {
            user,
            kept: HashMap::new(),
            glimpses: HashMap::new(),
            wanted: Vec::new(),
            loading: HashSet::new(),
            failed: HashSet::new(),
            absent: HashMap::new(),
            shown_by: HashMap::new(),
            bytes: 0,
            clock: 0,
            movement: None,
            close: None,
        });
        cx.set_global(Shared(pictures.clone()));
        pictures
    }

    /// The picture if it is there. Otherwise it is fetched.
    pub fn get(&mut self, id: Uuid, size: PreviewSize, cx: &mut Context<Self>) -> Option<Picture> {
        let key = (id, size);
        self.clock += 1;
        if let Some(kept) = self.kept.get_mut(&key) {
            kept.used = self.clock;
            return Some(kept.picture.clone());
        }
        if !self.loading.contains(&key) && !self.failed.contains(&key) {
            self.wanted.retain(|other| *other != key);
            self.wanted.push(key);
            // What was scrolled past long ago is not worth the wait.
            if self.wanted.len() > 200 {
                self.wanted.drain(..100);
            }
            self.load_more(cx);
        }
        None
    }

    /// As sharp as there is, for a photo that is this many pixels of the screen long. The hub makes that one when it is
    /// asked for, so it only follows when the large one is there and somebody stays with the photo.
    pub fn sharp(&mut self, photo: &WallPhoto, long: f32, cx: &mut Context<Self>) -> Option<Picture> {
        /// Of a large preview.
        const LONG: f32 = 1600.;
        const STAYS: Duration = Duration::from_millis(300);
        let key = (photo.id, PreviewSize::Screen);
        let has_more = photo.width.max(photo.height).is_some_and(|long| long as f32 > LONG);
        if photo.video || !has_more || long <= LONG {
            return None;
        }
        if self.kept.contains_key(&key) {
            return self.get(photo.id, key.1, cx);
        }
        let can_follow = self.kept.contains_key(&(photo.id, PreviewSize::Large))
            && !self.loading.contains(&key)
            && !self.failed.contains(&key);
        if can_follow && self.close.as_ref().is_none_or(|(close, _)| *close != photo.id) {
            let waits = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(STAYS).await;
                this.update(cx, |this, cx| {
                    this.get(key.0, key.1, cx);
                    this.close = None;
                })
                .ok();
            });
            self.close = Some((photo.id, waits));
        }
        None
    }

    /// The picture if it is there, for a photo of which the hub has made none yet.
    pub fn kept(&self, id: Uuid, size: PreviewSize) -> Option<Picture> {
        self.kept.get(&(id, size)).map(|kept| kept.picture.clone())
    }

    /// What to say about a photo that somebody opens and that does not come.
    pub fn absent(&self, id: Uuid) -> Option<SharedString> {
        self.absent.get(&id).cloned()
    }

    /// The blur that stands in for a picture.
    pub fn glimpse(&mut self, id: Uuid, hash: &[u8]) -> Option<Arc<RenderImage>> {
        self.clock += 1;
        if let Some((glimpse, used)) = self.glimpses.get_mut(&id) {
            *used = self.clock;
            return Some(glimpse.clone());
        }
        let (width, height, pixels) = thumbhash::thumb_hash_to_rgba(hash).ok()?;
        let tiny = RgbaImage::from_raw(width as u32, height as u32, pixels)?;
        // Enlarged smoothly here, because the graphics card would show the edges between the few pixels.
        let smooth = image::imageops::resize(&tiny, width as u32 * 3, height as u32 * 3, FilterType::CatmullRom);
        let image = for_screen(smooth);
        self.glimpses.insert(id, (image.clone(), self.clock));
        Some(image)
    }

    fn load_more(&mut self, cx: &mut Context<Self>) {
        while self.loading.len() < LOADING
            && let Some(key) = self.wanted.pop()
        {
            self.loading.insert(key);
            let session = Account::session(cx);
            cx.ask(
                async move {
                    let jpeg = session.preview(key.0, key.1).await?;
                    Ok::<_, hub_client::Error>(read_picture(jpeg).await)
                },
                move |this, answer, cx| {
                    this.loading.remove(&key);
                    match answer {
                        Ok(Ok(image)) => this.keep(key, image, cx),
                        Ok(Err(error)) => {
                            tracing::warn!(%error, "a preview cannot be read");
                            this.failed.insert(key);
                        }
                        // The large one is there and does nearly as well.
                        Err(error) if key.1 == PreviewSize::Screen => {
                            tracing::debug!(%error, "there is no sharper preview");
                            this.failed.insert(key);
                        }
                        Err(error) => {
                            tracing::debug!(%error, "a preview did not arrive");
                            this.failed.insert(key);
                            if this.absent.insert(key.0, words::explain(&error)).is_none() {
                                cx.emit(PictureEvent::Missing(key.0));
                            }
                            cx.spawn(async move |this, cx| {
                                cx.background_executor().timer(PAUSE).await;
                                this.update(cx, |this, cx| {
                                    this.failed.remove(&key);
                                    // Whoever still shows it asks for it again.
                                    this.changed(key.0, cx);
                                })
                            })
                            .detach();
                        }
                    }
                    this.load_more(cx);
                    this.changed(key.0, cx);
                },
            )
            .detach();
        }
    }

    /// A photo looks different now. What was there stays until the new one has arrived.
    pub fn renew(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.glimpses.remove(&id);
        self.failed.retain(|(other, _)| *other != id);
        let there = [PreviewSize::Screen, PreviewSize::Large, PreviewSize::Small].map(|size| (id, size));
        self.wanted.extend(there.into_iter().filter(|key| self.kept.contains_key(key)));
        self.load_more(cx);
    }

    /// The same if the new picture is there already.
    pub fn exchange(&mut self, id: Uuid, size: PreviewSize, image: Arc<RenderImage>, cx: &mut Context<Self>) {
        self.glimpses.remove(&id);
        self.keep((id, size), image, cx);
        self.changed(id, cx);
    }

    /// Something that this computer knows already, because the photo came from it.
    pub fn have(&mut self, id: Uuid, size: PreviewSize, image: Arc<RenderImage>, cx: &mut Context<Self>) {
        self.keep((id, size), image, cx);
        // Whoever has it before their eyes does not see it fade in again.
        if let Some(kept) = self.kept.get_mut(&(id, size)) {
            kept.picture.since = Instant::now().checked_sub(Duration::from_secs(1)).unwrap_or(kept.picture.since);
        }
        self.changed(id, cx);
    }

    /// Has a photo drawn again wherever it is shown.
    pub(crate) fn changed(&mut self, id: Uuid, cx: &mut Context<Self>) {
        // Those that still show it say so again while they are drawn.
        for view in self.shown_by.remove(&id).unwrap_or_default() {
            App::notify(cx, view);
        }
        cx.emit(PictureEvent::Changed(id));
        cx.notify();
    }

    fn keep(&mut self, key: Key, image: Arc<RenderImage>, cx: &mut Context<Self>) {
        if self.absent.remove(&key.0).is_some() {
            cx.emit(PictureEvent::Missing(key.0));
        }
        let size = image.size(0);
        let bytes = size.width.0 as usize * size.height.0 as usize * 4;
        self.bytes += bytes;
        let mut picture = Picture { image, since: Instant::now() };
        if let Some(old) = self.kept.remove(&key) {
            self.bytes -= old.bytes;
            // Nothing has to fade in where a picture was before.
            picture.since = old.picture.since;
            cx.drop_image(old.picture.image, None);
        }
        self.kept.insert(key, Kept { picture, bytes, used: self.clock });
        if self.glimpses.len() > GLIMPSES {
            let mut used: Vec<u64> = self.glimpses.values().map(|(_, used)| *used).collect();
            used.sort_unstable();
            let since = used[used.len() - GLIMPSES / 2];
            let old: Vec<_> = self.glimpses.extract_if(|_, (_, used)| *used < since).collect();
            for (id, (image, _)) in old {
                cx.drop_image(image, None);
                self.changed(id, cx);
            }
        }
        if self.bytes > ROOM {
            let mut oldest: Vec<(u64, Key)> = self.kept.iter().map(|(key, kept)| (kept.used, *key)).collect();
            oldest.sort_unstable_by_key(|(used, _)| *used);
            for (_, key) in oldest {
                if self.bytes <= ROOM * 3 / 4 {
                    break;
                }
                if let Some(kept) = self.kept.remove(&key) {
                    self.bytes -= kept.bytes;
                    cx.drop_image(kept.picture.image, None);
                    // A view that hasn't changed for long may still show it, and gets it again.
                    self.changed(key.0, cx);
                }
            }
        }
    }
}

/// Opens a file from the hub: a text here, and everything else in the program this person likes to use for it.
pub fn open_file(file: &File, cx: &mut App) -> Task<Result<(), Error>> {
    // The system would run a script, however long it is.
    if is_text(&file.name) && (file.size <= open::LONGEST_TEXT || open::is_program(&file.name)) {
        show_text(file, cx);
        return Task::ready(Ok(()));
    }
    open_elsewhere(file, cx)
}

/// The same, always in that program.
pub fn open_elsewhere(file: &File, cx: &mut App) -> Task<Result<(), Error>> {
    let (session, id) = (Account::session(cx), file.id);
    open::open_elsewhere(id, &file.name, async move |path: std::path::PathBuf| session.download(id, &path).await, cx)
}
