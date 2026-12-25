//! Where files from this computer can go: into a chat, an email, to the assistant or into the storage of the home. Each
//! section says what of it takes some, see [`Section::takes`](crate::Section::takes), so a new one only has to do that to
//! be in every list.

use std::{path::PathBuf, rc::Rc};

use gpui_kit::{App, SharedString};
use hub_ui::Sign;

/// Something that takes files.
#[derive(Clone)]
pub struct Taker {
    pub sign: Sign,
    pub name: SharedString,
    /// What happens to them there, or who is in it.
    pub note: SharedString,
    /// Whether it is one of the few places that are always there, and not one of many chats.
    pub is_place: bool,
    /// Nothing is sent before somebody has seen it there.
    pub take: Rc<dyn Fn(Vec<PathBuf>, &mut App)>,
}

impl Taker {
    pub fn new(
        sign: impl Into<Sign>,
        name: impl Into<SharedString>,
        note: impl Into<SharedString>,
        take: impl Fn(Vec<PathBuf>, &mut App) + 'static,
    ) -> Self {
        Self { sign: sign.into(), name: name.into(), note: note.into(), is_place: true, take: Rc::new(take) }
    }

    /// One of many, such as a chat.
    pub fn one_of_many(mut self) -> Self {
        self.is_place = false;
        self
    }
}
