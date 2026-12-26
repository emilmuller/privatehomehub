//! A wallpaper that moves: one of the scenes, or a photo, between the wallpaper of Windows and the icons on the desktop.
//!
//! The settings of Windows stay as they are. So people have their own wallpaper back as soon as this one is gone, also
//! when the program ends without a word.
//!
//! It has to cost next to nothing. Nothing is drawn where windows hide it, while something fills the screen, on battery
//! or without anybody in front of the screen, and otherwise the graphics card works on it for a small part of the time
//! only, see [`rate`]. Two threads do all of it. One has the windows and never waits for anything, because Explorer waits
//! for it: they are inside of the window with the icons. The other one draws.

pub mod covered;
#[cfg(windows)]
mod desktop;
#[cfg(windows)]
mod drawing;
mod rate;

use std::sync::{Arc, mpsc};

use hub_protocol::background::Scene;
use hub_scenes::Spot;
use image::RgbaImage;

/// What there is to see.
#[derive(Clone)]
pub enum Shows {
    /// The earth and the moon look the way they do from here.
    Scene { scene: Scene, home: Spot },
    /// Makes a picture that fills a screen of this size, with blue first.
    Photo(Arc<dyn Fn((u32, u32)) -> RgbaImage + Send + Sync>),
}

/// Why it stands still.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rests {
    /// Somebody doesn't want anything to move.
    NoMotion,
    Battery,
    /// A game, a video or a presentation fills the screen.
    FullScreen,
    /// Windows hide it on every screen.
    Hidden,
    /// Nobody is there: the screen is locked or off.
    Away,
    /// Somebody looks at this computer from another one, and every picture would have to go there.
    Remote,
    /// The graphics card has better things to do, or there is none.
    TooSlow,
}

/// What it says while it is there.
pub enum News {
    /// From now on it stands still, or goes on.
    Rests(Option<Rests>),
    /// It looks different, for whatever lies on the desktop and shows what is behind it. See [`Wallpaper::behind`].
    Changed,
    Failed(anyhow::Error),
}

/// What is to be seen on one screen, without anything that falls through it.
pub struct Behind {
    /// Where the screen begins, in the pixels of all screens.
    pub left: i32,
    pub top: i32,
    /// With blue first.
    pub picture: RgbaImage,
}

/// The wallpaper, for as long as somebody has this.
pub struct Wallpaper(mpsc::Sender<Order>);

#[cfg_attr(not(windows), expect(dead_code, reason = "nobody listens elsewhere"))]
enum Order {
    Show(Shows),
    MayMove(bool),
    Behind(mpsc::Sender<Vec<Behind>>),
    #[cfg(windows)]
    Told(desktop::Told),
    End,
}

/// Whether this system has a place for it.
pub fn is_possible() -> bool {
    cfg!(windows)
}

impl Wallpaper {
    /// Shows it on every screen. `news` is called on another thread.
    pub fn begin(shows: Shows, may_move: bool, news: impl Fn(News) + Send + 'static) -> anyhow::Result<Self> {
        #[cfg(windows)]
        return drawing::begin(shows, may_move, news);
        #[cfg(not(windows))]
        {
            drop((shows, may_move, news));
            anyhow::bail!("only on Windows")
        }
    }

    /// Something else from now on.
    pub fn show(&self, shows: Shows) {
        self.tell(Order::Show(shows));
    }

    pub fn may_move(&self, may_move: bool) {
        self.tell(Order::MayMove(may_move));
    }

    /// What is to be seen on each screen. It takes a moment, and none comes if there is nothing to see yet.
    pub fn behind(&self) -> mpsc::Receiver<Vec<Behind>> {
        let (give, take) = mpsc::channel();
        self.tell(Order::Behind(give));
        take
    }

    fn tell(&self, order: Order) {
        // Whoever drew has said why it doesn't any more.
        let _ = self.0.send(order);
    }
}

impl Drop for Wallpaper {
    fn drop(&mut self) {
        self.tell(Order::End);
    }
}
