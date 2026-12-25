//! What the files of mails look like, back from the hub. It is kept in memory only.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use gpui_kit::{App, Context, Entity, RenderImage};
use hub_app::{Account, keep, online};
use hub_client::{Error, open_picture, protocol::mail::FileLook};
use image::{Frame, RgbaImage};
use uuid::Uuid;

/// In bytes, for all pictures together. The oldest go first.
const ROOM: usize = 250 << 20;

/// A page of a file, or a photo. Small is for a list, and large for a whole window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Sheet {
    pub mail: Uuid,
    pub file: u32,
    pub page: u32,
    pub is_large: bool,
}

struct Kept {
    image: Arc<RenderImage>,
    bytes: usize,
    used: u64,
}

/// Those of whoever is signed in.
#[derive(Default)]
pub struct Looks {
    looks: HashMap<(Uuid, u32), FileLook>,
    kept: HashMap<Sheet, Kept>,
    asked: HashSet<(Uuid, u32)>,
    loading: HashSet<Sheet>,
    failed: HashSet<Sheet>,
    bytes: usize,
    clock: u64,
}

impl Looks {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |_| Self::default())
    }

    /// The pages of a file. None as long as the hub looks at it.
    pub fn look(&mut self, mail: Uuid, file: u32, cx: &mut Context<Self>) -> Option<&FileLook> {
        let of = (mail, file);
        if !self.looks.contains_key(&of) && self.asked.insert(of) {
            let session = Account::session(cx);
            let answer = online(cx, async move { session.mail_file_look(mail, file).await });
            cx.spawn(async move |this, cx| {
                let answer = answer.await;
                this.update(cx, |this, cx| {
                    match answer {
                        Ok(look) => drop(this.looks.insert(of, look)),
                        // Asked for again when it is drawn the next time.
                        Err(Error::Unreachable) => drop(this.asked.remove(&of)),
                        Err(_) => drop(this.looks.insert(of, FileLook::default())),
                    }
                    cx.notify();
                })
            })
            .detach();
        }
        self.looks.get(&of)
    }

    /// The picture if it is there. Otherwise it is fetched.
    pub fn picture(&mut self, sheet: Sheet, cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {
        if let Some(there) = self.known(sheet) {
            return Some(there);
        }
        if !self.failed.contains(&sheet) && self.loading.insert(sheet) {
            let session = Account::session(cx);
            let Sheet { mail, file, page, is_large } = sheet;
            let answer = online(cx, async move {
                let bytes = session.mail_file_page(mail, file, page, is_large).await?;
                let open = move || open_picture(&bytes).map(|picture| for_screen(picture.into_rgba8()));
                Ok::<_, Error>(tokio::task::spawn_blocking(open).await.unwrap_or(None))
            });
            cx.spawn(async move |this, cx| {
                let answer = answer.await;
                this.update(cx, |this, cx| {
                    this.loading.remove(&sheet);
                    match answer {
                        Ok(Some(image)) => this.keep(sheet, image, cx),
                        Err(Error::Unreachable) => {}
                        _ => drop(this.failed.insert(sheet)),
                    }
                    cx.notify();
                })
            })
            .detach();
        }
        None
    }

    /// The same without asking the hub for it.
    pub fn known(&mut self, sheet: Sheet) -> Option<Arc<RenderImage>> {
        self.clock += 1;
        let kept = self.kept.get_mut(&sheet)?;
        kept.used = self.clock;
        Some(kept.image.clone())
    }

    /// Whether nobody can see anything in it.
    pub fn has_failed(&self, sheet: Sheet) -> bool {
        self.failed.contains(&sheet)
    }

    fn keep(&mut self, sheet: Sheet, image: Arc<RenderImage>, cx: &mut Context<Self>) {
        let size = image.size(0);
        let bytes = size.width.0 as usize * size.height.0 as usize * 4;
        self.bytes += bytes;
        self.kept.insert(sheet, Kept { image, bytes, used: self.clock });
        while self.bytes > ROOM
            && self.kept.len() > 1
            && let Some(oldest) = self.kept.iter().min_by_key(|(_, kept)| kept.used).map(|(sheet, _)| *sheet)
            && let Some(gone) = self.kept.remove(&oldest)
        {
            self.bytes -= gone.bytes;
            cx.drop_image(gone.image, None);
        }
    }
}

/// The graphics card wants blue first.
fn for_screen(mut pixels: RgbaImage) -> Arc<RenderImage> {
    pixels.pixels_mut().for_each(|pixel| pixel.0.swap(0, 2));
    Arc::new(RenderImage::new(vec![Frame::new(pixels)]))
}
