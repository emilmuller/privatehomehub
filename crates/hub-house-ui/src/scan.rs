//! Reads QR codes with the camera of this computer, and shows what it sees. The camera is on for as long as this is there.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread,
};

use futures::{StreamExt, channel::mpsc};
use gpui_kit::prelude::*;
use gpui_kit::{Context, EventEmitter, SharedString, Window, canvas, div, px, relative};
use hub_ui::{ActiveStyle, Icon, MovingPicture, StyledText};
use hub_video::{Image, VideoError};

/// The picture that people see, twice as large as it is drawn, for sharp screens.
const WIDE: u32 = 800;
const HIGH: u32 = 450;
/// How round its corners are, in its own pixels.
const ROUND: u32 = 24;

/// It has read this.
pub struct Scanned(pub String);

pub struct Scanner {
    /// The last picture, until it is drawn.
    next: Option<Image>,
    picture: Option<MovingPicture>,
    trouble: Option<SharedString>,
    is_wanted: Arc<AtomicBool>,
}

impl EventEmitter<Scanned> for Scanner {}

enum Seen {
    Picture(Image),
    Code(String),
    Trouble(VideoError),
}

impl Scanner {
    /// Turns the camera on. Only for somebody who has asked for that.
    pub fn new(cx: &mut Context<Self>) -> Self {
        let is_wanted = Arc::new(AtomicBool::new(true));
        // When nobody draws them fast enough, some pictures are left out.
        let (mut says, mut said) = mpsc::channel(2);
        let wanted = is_wanted.clone();
        thread::spawn(move || {
            let say = |seen| {
                // Codes and trouble must not get lost, and there is time for them.
                let is_picture = matches!(seen, Seen::Picture(_));
                match is_picture {
                    true => drop(says.clone().try_send(seen)),
                    false => drop(futures::executor::block_on(futures::SinkExt::send(&mut says.clone(), seen))),
                }
            };
            if let Err(error) = film(&wanted, &say) {
                tracing::info!(%error, "The camera can't be used to scan a code");
                say(Seen::Trouble(error));
            }
            says.close_channel();
        });
        cx.spawn(async move |this, cx| {
            while let Some(seen) = said.next().await {
                let told = this.update(cx, |this: &mut Self, cx| {
                    match seen {
                        Seen::Picture(picture) => this.next = Some(picture),
                        Seen::Code(code) => cx.emit(Scanned(code)),
                        Seen::Trouble(error) => this.trouble = Some(in_words(&error)),
                    }
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
        })
        .detach();
        Self { next: None, picture: None, trouble: None, is_wanted }
    }

    fn take(&mut self, window: &mut Window) {
        let Some(image) = self.next.take() else { return };
        let (size, row) = ((image.width, image.height), image.width * 4);
        // The graphics card may have been reset, and then it takes a new one.
        let is_written = match &mut self.picture {
            Some(picture) if picture.size() == size => picture.write(&image.data, row, window).is_ok(),
            _ => false,
        };
        if !is_written {
            let made = MovingPicture::new(size, &image.data, row, window);
            self.picture = made.inspect_err(|error| tracing::debug!(%error, "a picture can't be shown")).ok();
        }
    }
}

impl Drop for Scanner {
    fn drop(&mut self) {
        self.is_wanted.store(false, Relaxed);
    }
}

fn in_words(error: &VideoError) -> SharedString {
    let system = if cfg!(windows) { "Windows" } else { "The system" };
    match error {
        VideoError::None | VideoError::Gone => "No camera found".into(),
        VideoError::NotAllowed => format!("{system} is blocking the camera").into(),
        VideoError::NoMedia => "This Windows needs its Media Feature Pack to use the camera".into(),
        _ => "Can't use the camera. Another app may be using it".into(),
    }
}

/// Whether there is a camera to scan with. This can take a moment.
pub fn has_camera() -> bool {
    #[cfg(windows)]
    return !hub_video::cameras().is_empty();
    #[cfg(not(any(windows, target_family = "wasm")))]
    return pretend().is_some();
    #[cfg(target_family = "wasm")]
    return false;
}

/// A picture in place of a camera, for trying this where there is none.
#[cfg(not(any(windows, target_family = "wasm")))]
fn pretend() -> Option<std::path::PathBuf> {
    std::env::var_os("HOMEHUB_PRETEND_CAMERA").filter(|_| cfg!(debug_assertions)).map(Into::into)
}

/// Says what the camera sees, and what it can read there, until nobody wants to know it any more.
#[cfg(windows)]
fn film(is_wanted: &AtomicBool, say: &(impl Fn(Seen) + Sync)) -> hub_video::Result<()> {
    use std::{
        sync::mpsc::sync_channel,
        time::{Duration, Instant},
    };

    use hub_video::{Camera, Gpu, Shape};

    /// Codes are small, so it takes all that a camera has.
    const MOST: Shape = Shape { width: 1920, height: 1080, pace: 30 };
    const READS: Duration = Duration::from_millis(120);

    let gpu = Gpu::open()?;
    let mut camera = Camera::open(&gpu, None, MOST)?;
    // Reading takes longer than the time between two pictures.
    let (gives, given) = sync_channel::<Image>(1);
    thread::scope(|scope| {
        scope.spawn(move || {
            for image in given {
                read(&image).into_iter().for_each(|code| say(Seen::Code(code)));
            }
        });
        let mut last = Instant::now();
        while is_wanted.load(Relaxed) {
            let (_, seen) = camera.wait()?;
            if last.elapsed() >= READS {
                last = Instant::now();
                _ = gives.try_send(gpu.show(&seen, seen.width, seen.height)?);
            }
            // People know themselves from a mirror, and find the place for the code more easily there.
            say(Seen::Picture(rounded(gpu.show(&seen, WIDE, HIGH)?.mirrored())));
        }
        drop(gives);
        Ok(())
    })
}

#[cfg(target_family = "wasm")]
fn film(_: &AtomicBool, _: &(impl Fn(Seen) + Sync)) -> hub_video::Result<()> {
    Err(VideoError::None)
}

#[cfg(not(any(windows, target_family = "wasm")))]
fn film(is_wanted: &AtomicBool, say: &(impl Fn(Seen) + Sync)) -> hub_video::Result<()> {
    let picture = pretend().and_then(|path| image::open(path).ok()).ok_or(VideoError::None)?;
    let small = picture.resize_to_fill(WIDE, HIGH, image::imageops::FilterType::Triangle);
    let of = |picture: image::DynamicImage| {
        let mut data = picture.into_rgba8();
        data.pixels_mut().for_each(|pixel| pixel.0.swap(0, 2));
        Image { width: data.width(), height: data.height(), data: data.into_raw() }
    };
    say(Seen::Picture(rounded(of(small).mirrored())));
    let whole = of(picture);
    for _ in 0..30 {
        thread::sleep(std::time::Duration::from_millis(100));
        if !is_wanted.load(Relaxed) {
            return Ok(());
        }
    }
    read(&whole).into_iter().for_each(|code| say(Seen::Code(code)));
    Ok(())
}

/// What the QR codes in a picture say.
fn read(image: &Image) -> Vec<String> {
    let (width, height) = (image.width as usize, image.height as usize);
    let mut seen = rqrr::PreparedImage::prepare_from_greyscale(width, height, |x, y| {
        let at = (y * width + x) * 4;
        let [blue, green, red] = [0, 1, 2].map(|part| u32::from(image.data[at + part]));
        ((blue * 29 + green * 150 + red * 77) >> 8) as u8
    });
    seen.detect_grids().iter().filter_map(|grid| Some(grid.decode().ok()?.1)).collect()
}

/// Makes the corners see-through, because a window can only cut a picture straight.
fn rounded(mut image: Image) -> Image {
    let (width, height, radius) = (image.width, image.height, ROUND as f32);
    for y in 0..ROUND {
        for x in 0..ROUND {
            let away = (radius - x as f32 - 0.5).hypot(radius - y as f32 - 0.5) - radius;
            let alpha = ((0.5 - away).clamp(0., 1.) * 255.) as u8;
            for (x, y) in [(x, y), (width - 1 - x, y), (x, height - 1 - y), (width - 1 - x, height - 1 - y)] {
                image.data[((y * width + x) * 4 + 3) as usize] = alpha;
            }
        }
    }
    image
}

impl Render for Scanner {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.take(window);
        let style = cx.style();
        let place = div().relative().w_full().h(relative(1.)).rounded(px(12.)).overflow_hidden();
        if self.picture.is_none() {
            let words = self.trouble.clone().unwrap_or_else(|| "Starting camera".into());
            let icon = Icon::Named(if self.trouble.is_some() { "video-off" } else { "camera" });
            let color = style.colors.text_secondary;
            return place.bg(style.colors.subtle_hover).child(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(10.))
                    .child(icon.size(px(28.)).text_color(color))
                    .child(div().text_body(&style).text_color(color).child(words)),
            );
        }
        let this = cx.entity();
        let drawn = canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                if let Some(picture) = &this.read(cx).picture {
                    picture.paint(bounds, window);
                }
            },
        );
        // Where the code should be.
        let frame = div().h(relative(0.6)).aspect_square().rounded(px(18.)).border_2().border_color(gpui_kit::white());
        place
            .child(drawn.absolute().inset_0())
            .child(div().absolute().inset_0().flex().items_center().justify_center().child(frame))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A code of this many pixels for each of its dots, on a gray wall that gets darker to one side.
    fn picture(code: &str, dot: u32) -> Image {
        let code = qrcode::QrCode::new(code).unwrap();
        let (dots, inside) = (code.width() as u32, code.to_colors());
        let (width, height) = (640, 480);
        let (left, top) = (width / 2 - dots * dot / 2, height / 2 - dots * dot / 2);
        let mut data = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let is_near = |at: u32, from: u32| (from..from + dots * dot).contains(&at);
                let is_paper = x + 4 * dot >= left
                    && x < left + (dots + 4) * dot
                    && y + 4 * dot >= top
                    && y < top + (dots + 4) * dot;
                let is_dark = is_near(x, left) && is_near(y, top) && {
                    let at = ((y - top) / dot * dots + (x - left) / dot) as usize;
                    inside[at] == qrcode::Color::Dark
                };
                let light = if is_dark {
                    60
                } else if is_paper {
                    215
                } else {
                    120
                };
                let light = (light as f32 * (1. - x as f32 / width as f32 * 0.4)) as u8;
                data.extend([light, light, light, 255]);
            }
        }
        Image { width, height, data }
    }

    #[test]
    fn reads_the_code_of_a_device() {
        for dot in [3, 5, 9] {
            assert_eq!(read(&picture("MT:Y.K9042C00KA0648G00", dot)), ["MT:Y.K9042C00KA0648G00"], "{dot} pixels");
        }
    }

    #[test]
    fn cuts_only_the_corners() {
        let (width, height) = (100, 80);
        let image = rounded(Image { width, height, data: vec![255; (width * height * 4) as usize] });
        let alpha = |x: u32, y: u32| image.data[((y * width + x) * 4 + 3) as usize];
        assert_eq!([alpha(0, 0), alpha(99, 0), alpha(0, 79), alpha(99, 79)], [0; 4]);
        assert_eq!([alpha(50, 0), alpha(0, 40), alpha(50, 40), alpha(12, 12)], [255; 4]);
    }
}
