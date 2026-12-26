//! In a browser, nothing is downloaded apart from the page. What others have to download is not there.

use gpui_kit::{App, Context, SharedString};
use hub_client::protocol::background::Scene;
use hub_ui::{Notice, Tone};

pub(crate) fn init(_: &mut App) {}

/// What needs something that may have to be downloaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum For {
    Background(Scene),
    Calls,
    Diagrams,
}

/// Something that is being downloaded, or couldn't be.
pub struct Awaited {
    pub words: SharedString,
    /// The same right below what it is for.
    pub short: SharedString,
    pub failed: bool,
}

pub fn awaited(_: For, _: &App) -> Option<Awaited> {
    None
}

impl Awaited {
    pub fn notice(self) -> Notice {
        Notice::new(if self.failed { Tone::Caution } else { Tone::Info }, self.words)
    }
}

pub fn on_awaited<T: 'static>(_: &mut Context<T>) {}
