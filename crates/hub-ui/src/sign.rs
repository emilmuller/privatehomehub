use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Pixels, SharedString, Window, px};
use uuid::Uuid;

use crate::{
    ActiveStyle, AppIcon, Avatar, Icon,
    people::{emoji_face, together},
};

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
    /// A group without a picture: two of those in it, the first in front.
    Two([OneOfTwo; 2]),
}

/// The name of somebody, and who it is, for their picture.
pub type OneOfTwo = (SharedString, Option<Uuid>);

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
            Self::Icon(icon) => AppIcon::new(*icon, size).into_any_element(),
            // Icons have some air around them.
            Self::Face { name, person } => Avatar::new(name.clone()).of(*person).size(size + px(2.)).into_any_element(),
            Self::Emoji { emoji, name } => emoji_face(emoji, name, size + px(2.)),
            Self::Two(faces) => Two { faces: faces.clone(), size: size + px(2.) }.into_any_element(),
        }
    }
}

#[derive(IntoElement)]
struct Two {
    faces: [OneOfTwo; 2],
    size: Pixels,
}

impl RenderOnce for Two {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let [front, behind] = self.faces.map(|(name, person)| Avatar::new(name).of(person));
        together(front, behind, self.size, cx.style().colors.window)
    }
}
