use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Pixels, SharedString, Window, px};
use uuid::Uuid;

use crate::{
    ActiveStyle, AppIcon, Avatar, Icon,
    people::{GROUP, LEAST_FACE, emoji_face, group_tile, has_room_for_two, together},
};

/// The small picture of what a window or a tab shows: in the title, on the taskbar, and where windows are listed.
#[derive(Clone, PartialEq)]
pub enum Sign {
    Icon(Icon),
    /// The picture is that of the person.
    Face {
        name: SharedString,
        person: Option<Uuid>,
    },
    /// A group or a chat with a photo of its own, which is known like that of a person.
    Photo {
        name: SharedString,
        of: Uuid,
    },
    /// A group that has an emoji for a picture.
    Emoji {
        emoji: SharedString,
        name: SharedString,
    },
    /// A group without a picture: two of those in it, the first in front.
    Two {
        name: SharedString,
        faces: [OneOfTwo; 2],
    },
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

    /// With less room than a face needs, icons stand for people and groups.
    pub fn size(&self, size: Pixels) -> AnyElement {
        // Icons have some air around them.
        let wide = size + px(2.);
        let has_room = wide >= LEAST_FACE;
        match self {
            Self::Icon(icon) => AppIcon::new(*icon, size).into_any_element(),
            Self::Face { name, person } if has_room => {
                Avatar::new(name.clone()).of(*person).size(wide).into_any_element()
            }
            Self::Photo { name, of } if has_room => {
                Avatar::new(name.clone()).of(*of).size(wide).round(GROUP).into_any_element()
            }
            Self::Emoji { emoji, name } => emoji_face(emoji, name, wide),
            Self::Two { faces, .. } if has_room_for_two(wide) => {
                Two { faces: faces.clone(), size: wide }.into_any_element()
            }
            Self::Two { name, .. } if has_room => group_tile(name, wide),
            Self::Face { .. } => AppIcon::new(Icon::Person, size).into_any_element(),
            Self::Photo { .. } | Self::Two { .. } => AppIcon::new(Icon::Named("group"), size).into_any_element(),
        }
    }

    /// Whether it needs the room of a face, see [`LEAST_FACE`].
    pub(crate) fn is_face(&self) -> bool {
        matches!(self, Self::Face { .. } | Self::Photo { .. })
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
