//! There is no web engine for programs in a browser yet, only the picture that the hub takes, see `still`. The page itself
//! could run them in a frame that reaches nothing: [`Sealed`] would be that frame.

use std::{convert::Infallible, path::PathBuf, sync::Arc};

use futures::future::BoxFuture;
use gpui_kit::{App, RenderImage};
use hub_sealed::{Begin, Said, Tell};
use hub_ui::blue_first;
use tokio::sync::{mpsc, watch};
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum BrowserError {
    #[error("Programs don't run in a browser")]
    Missing,
    #[error("The program was closed")]
    Gone,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
    pub is_phone: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Down,
    Up,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

#[derive(Clone, Copy, Default)]
#[expect(dead_code, reason = "nothing runs that could want to know")]
pub struct Held {
    pub alt: bool,
    pub control: bool,
    pub command: bool,
    pub shift: bool,
}

pub fn in_browsers<'a>(name: &'a str, text: Option<&'a str>) -> (&'a str, Option<&'a str>) {
    (name, text)
}

/// A program that runs, of which there are none.
pub struct Sealed(View);

#[derive(Clone)]
pub struct View(Infallible);

impl Sealed {
    pub fn view(&self) -> &View {
        &self.0
    }

    pub fn tell(&self, _: &Tell) {
        match self.0.0 {}
    }

    pub fn ask(&self) -> u64 {
        match self.0.0 {}
    }

    pub fn rest(&self, _: bool) {
        match self.0.0 {}
    }
}

impl View {
    pub fn size(&self) -> Size {
        match self.0 {}
    }

    pub fn set_size(&self, _: Size) {
        match self.0 {}
    }

    pub fn point(&self, _: (f32, f32), _: bool) {
        match self.0 {}
    }

    pub fn write(&self, _: &str) {
        match self.0 {}
    }

    pub fn press_with(&self, _: MouseButton, _: Press, _: (f32, f32), _: usize) {
        match self.0 {}
    }

    pub fn scroll(&self, _: (f32, f32), _: (f32, f32)) {
        match self.0 {}
    }

    pub fn key(&self, _: &str, _: Option<&str>, _: Held, _: Press) {
        match self.0 {}
    }

    pub fn key_again(&self, _: &str, _: Option<&str>, _: Held) {
        match self.0 {}
    }
}

#[derive(Clone)]
pub(crate) struct Browsers;

impl Browsers {
    pub fn is_there() -> bool {
        false
    }

    pub fn sharp(self, _: f32) -> Self {
        self
    }

    pub async fn stop(&self) {}
}

pub(crate) fn browsers(_: &App) -> Browsers {
    Browsers
}

pub(crate) struct Started {
    pub sealed: Sealed,
    pub said: mpsc::Receiver<Said>,
    pub pictures: watch::Receiver<Option<Arc<RenderImage>>>,
}

#[derive(Debug)]
#[expect(dead_code, reason = "nothing runs that could want something")]
pub enum Wanted {
    Library(String),
    File(Uuid),
}

pub type Bring = Arc<dyn Fn(Wanted) -> BoxFuture<'static, Option<Vec<u8>>> + Send + Sync>;

pub(crate) async fn start(
    _: Browsers,
    _: Begin,
    _: Size,
    _: Bring,
    _: Option<PathBuf>,
) -> Result<Started, BrowserError> {
    Err(BrowserError::Missing)
}

/// The pixels of a picture, for the graphics card.
pub(crate) fn read(picture: &[u8]) -> Option<Arc<RenderImage>> {
    let reader = image::ImageReader::new(std::io::Cursor::new(picture)).with_guessed_format().ok()?;
    let mut pixels = reader.decode().ok()?.into_rgba8();
    pixels.pixels_mut().for_each(|pixel| pixel.0.swap(0, 2));
    Some(blue_first(pixels))
}
