//! Pictures in chats, back from the hub. What was opened is kept in memory only.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Instant,
};

use gpui_kit::{App, Context, Entity, RenderImage};
use hub_app::{Account, keep, online};
use hub_client::{Error, SentFile, messenger::Attachment, open_picture};
use image::{Frame, RgbaImage, imageops::FilterType};
use uuid::Uuid;

/// In bytes, for everything that was opened. The oldest go first.
const ROOM: usize = 300 << 20;

#[derive(Clone)]
pub struct Picture {
    pub image: Arc<RenderImage>,
    /// For fading in.
    pub since: Instant,
}

/// The pictures of whoever is signed in.
#[derive(Default)]
pub struct Pictures {
    kept: HashMap<Uuid, (Picture, usize, u64)>,
    glimpses: HashMap<Uuid, Arc<RenderImage>>,
    loading: HashSet<Uuid>,
    failed: HashSet<Uuid>,
    bytes: usize,
    clock: u64,
}

impl Pictures {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |_| Self::default())
    }

    /// The picture if it is there. Otherwise it is fetched.
    pub fn get(&mut self, chat: Uuid, file: &Attachment, whole: bool, cx: &mut Context<Self>) -> Option<Picture> {
        let wanted = match &file.preview {
            Some(preview) if !whole || file.is_video() => SentFile { id: preview.id, key: preview.key.clone() },
            _ => file.into(),
        };
        let id = wanted.id;
        self.clock += 1;
        if let Some((picture, _, used)) = self.kept.get_mut(&id) {
            *used = self.clock;
            return Some(picture.clone());
        }
        if !self.failed.contains(&id) && self.loading.insert(id) {
            let session = Account::session(cx);
            let answer = online(cx, async move {
                let bytes = session.chat_file(chat, &wanted).await?;
                let picture =
                    tokio::task::spawn_blocking(move || open_picture(&bytes).map(|it| for_screen(it.into_rgba8())));
                Ok::<_, Error>(picture.await.unwrap_or(None))
            });
            cx.spawn(async move |this, cx| {
                let answer = answer.await;
                this.update(cx, |this, cx| {
                    this.loading.remove(&id);
                    match answer {
                        Ok(Some(image)) => this.keep(id, image, cx),
                        // Asked for again when it is drawn the next time.
                        Err(Error::Unreachable) => {}
                        _ => drop(this.failed.insert(id)),
                    }
                    cx.notify();
                })
            })
            .detach();
        }
        None
    }

    pub fn has_failed(&self, file: &Attachment) -> bool {
        self.failed.contains(&file.preview.as_ref().map_or(file.id, |preview| preview.id))
    }

    /// The blur that stands in for a picture.
    pub fn glimpse(&mut self, file: &Attachment) -> Option<Arc<RenderImage>> {
        if let Some(glimpse) = self.glimpses.get(&file.id) {
            return Some(glimpse.clone());
        }
        let (width, height, pixels) = thumbhash::thumb_hash_to_rgba(&file.glimpse.as_ref()?.0).ok()?;
        let tiny = RgbaImage::from_raw(width as u32, height as u32, pixels)?;
        // Enlarged smoothly here, because the graphics card would show the edges between the few pixels.
        let smooth = image::imageops::resize(&tiny, width as u32 * 3, height as u32 * 3, FilterType::CatmullRom);
        let image = for_screen(smooth);
        self.glimpses.insert(file.id, image.clone());
        Some(image)
    }

    fn keep(&mut self, id: Uuid, image: Arc<RenderImage>, cx: &mut Context<Self>) {
        let size = image.size(0);
        let bytes = size.width.0 as usize * size.height.0 as usize * 4;
        self.bytes += bytes;
        self.kept.insert(id, (Picture { image, since: Instant::now() }, bytes, self.clock));
        while self.bytes > ROOM
            && self.kept.len() > 1
            && let Some(oldest) = self.kept.iter().min_by_key(|(_, (_, _, used))| *used).map(|(id, _)| *id)
            && let Some((picture, bytes, _)) = self.kept.remove(&oldest)
        {
            self.bytes -= bytes;
            cx.drop_image(picture.image, None);
        }
    }
}

/// The graphics card wants blue first.
pub fn for_screen(mut pixels: RgbaImage) -> Arc<RenderImage> {
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![Frame::new(pixels)]))
}
