//! Photos that go by on their own, on the whole screen.

use std::time::{Duration, Instant};

use gpui_kit::{App, Bounds, Context, Pixels, Task, Window, point, px, size};
use hub_client::protocol::{PreviewSize, WallPhoto};

use crate::{pictures::Pictures, viewer::Viewer};

/// How long each photo stays.
const STAY: Duration = Duration::from_millis(5500);
/// How long one takes to become the next.
const FADE: f32 = 1.1;
/// How long it takes to come to rest.
const SETTLE: f32 = 2.6;
/// How much of a photo may be cut off so that it fills the screen.
const LOSS: f32 = 0.16;

pub struct Slides {
    /// From the last photo to the first one. The oldest is the last one, and stories begin there.
    back: bool,
    /// The photo before, and since when it goes.
    pub leaving: Option<(usize, Instant)>,
    /// None while somebody has it wait.
    clock: Option<Task<()>>,
    /// The screen stays on as long as this is there.
    _awake: Option<keepawake::KeepAwake>,
}

impl Slides {
    pub fn new(back: bool, cx: &mut Context<Viewer>) -> Self {
        let awake = keepawake::Builder::default()
            .display(true)
            .reason("Showing photos")
            .app_name("Home Hub")
            .app_reverse_domain("com.privatehomehub.desktop")
            .create();
        if let Err(error) = &awake {
            tracing::warn!(%error, "the screen may turn off during the slideshow");
        }
        Self { back, leaving: None, clock: Some(Self::wait(cx)), _awake: awake.ok() }
    }

    fn wait(cx: &mut Context<Viewer>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(STAY).await;
            // The next one is asked for long before. With a slow connection, this one stays until it is there.
            for _ in 0..100 {
                match this.update(cx, |this, cx| this.is_next_slide_ready(cx)) {
                    Ok(false) => cx.background_executor().timer(Duration::from_millis(100)).await,
                    Ok(true) => break,
                    Err(_) => return,
                }
            }
            let _ = this.update(cx, Viewer::next_slide);
        })
    }

    pub fn is_paused(&self) -> bool {
        self.clock.is_none()
    }

    pub fn pause(&mut self) {
        self.clock = None;
    }

    /// The photo in view gets its whole time.
    pub fn start_over(&mut self, cx: &mut Context<Viewer>) {
        self.clock = Some(Self::wait(cx));
    }

    /// Which one comes after `index`. Videos open in a player of their own, so they are left out.
    pub fn next(&self, photos: &[WallPhoto], index: usize) -> Option<usize> {
        let count = photos.len();
        (1..count)
            .map(|step| if self.back { (index + count - step) % count } else { (index + step) % count })
            .find(|&next| !photos[next].video)
    }

    /// How far the change from the photo before to this one is, or None if it is over.
    pub fn fade(&mut self, window: &Window, cx: &App) -> Option<(usize, f32)> {
        let (before, since) = self.leaving?;
        let share = since.elapsed().as_secs_f32() / FADE;
        if share >= 1. || cx.reduce_motion() {
            return None;
        }
        window.request_animation_frame();
        Some((before, share * share * (3. - 2. * share)))
    }

    /// Where the photo in view goes. It arrives a little larger, and comes to rest.
    pub fn place(&self, photo: &WallPhoto, screen: Bounds<Pixels>, window: &Window, cx: &App) -> Bounds<Pixels> {
        let share = self.leaving.map_or(1., |(_, since)| since.elapsed().as_secs_f32() / SETTLE);
        if share >= 1. || cx.reduce_motion() {
            return resting(photo, screen);
        }
        window.request_animation_frame();
        let larger = 1. + 0.045 * (1. - share).powi(3);
        let place = resting(photo, screen);
        let grown = size(place.size.width * larger, place.size.height * larger);
        Bounds::new(place.center() - point(grown.width / 2., grown.height / 2.), grown)
    }
}

/// The whole screen if that cuts off little, otherwise as much of it as the photo can get.
pub fn resting(photo: &WallPhoto, screen: Bounds<Pixels>) -> Bounds<Pixels> {
    let (width, height) = (photo.width.unwrap_or(4).max(1) as f32, photo.height.unwrap_or(3).max(1) as f32);
    let (across, down) = (screen.size.width.as_f32() / width, screen.size.height.as_f32() / height);
    let (least, most) = (across.min(down), across.max(down));
    let scale = if 1. - least / most <= LOSS { most } else { least };
    let place = size(px(width * scale), px(height * scale));
    Bounds::new(screen.center() - point(place.width / 2., place.height / 2.), place)
}

/// Whether there is anything to show.
pub fn can_show(photos: &[WallPhoto]) -> bool {
    photos.iter().filter(|photo| !photo.video).nth(1).is_some()
}

/// Whether the large picture is there already. Asks for it if not.
pub fn is_ready(photo: &WallPhoto, pictures: &mut Pictures, cx: &mut Context<Pictures>) -> bool {
    photo.glimpse.is_none() || pictures.get(photo.id, PreviewSize::Large, cx).is_some()
}
