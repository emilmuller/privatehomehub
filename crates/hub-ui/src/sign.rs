use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Pixels, SharedString, px};
use uuid::Uuid;

use crate::{Avatar, Icon, people::emoji_face};

/// The small picture of what a window or a tab shows: in the title, on the taskbar, and where windows are listed.
#[derive(Clone, PartialEq)]
pub enum Sign {
    Icon(Icon),
    /// A person or a group. The picture is that of the person.
    Face {
        name: SharedString,
        person: Option<Uuid>,
    },
    /// A group that has an emoji for a picture.
    Emoji {
        emoji: SharedString,
        name: SharedString,
    },
}

impl From<Icon> for Sign {
    fn from(icon: Icon) -> Self {
        Self::Icon(icon)
    }
}

impl Sign {
    pub fn small(&self) -> AnyElement {
        self.size(px(16.))
    }

    pub fn size(&self, size: Pixels) -> AnyElement {
        match self {
            Self::Icon(icon) => icon.size(size).painted().flex_none().into_any_element(),
            // Icons have some air around them.
            Self::Face { name, person } => Avatar::new(name.clone()).of(*person).size(size + px(2.)).into_any_element(),
            Self::Emoji { emoji, name } => emoji_face(emoji, name, size + px(2.)),
        }
    }
}
