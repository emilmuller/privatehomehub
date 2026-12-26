//! The colors of macOS 27. Every color of the hub is one of these or made from them, so that a calendar, an icon and a chart
//! that are green have the same green. Pages get theirs from the style of the app (`Colors` in `hub-ui`), where each has a
//! meaning, and come here only for things that have a color of their own.
//!
//! A color is a number such as `0x0088ff`, with red, green and blue, because this is also used where nothing is drawn.
//!
//! The values are from <https://developer.apple.com/design/human-interface-guidelines/color>. What that page doesn't say was
//! measured on pictures of macOS 27.

use serde::{Deserialize, Serialize};

/// One of the system colors, by the name that Apple has for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Hue {
    Red,
    Orange,
    Yellow,
    Green,
    Mint,
    Teal,
    Cyan,
    Blue,
    Indigo,
    Purple,
    Pink,
    Brown,
    Gray,
}

impl Hue {
    /// Around the color wheel, as people see them when they pick one. The last two have no place on it.
    pub const ALL: [Self; 13] = [
        Self::Red,
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Mint,
        Self::Teal,
        Self::Cyan,
        Self::Blue,
        Self::Indigo,
        Self::Purple,
        Self::Pink,
        Self::Brown,
        Self::Gray,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Red => "Red",
            Self::Orange => "Orange",
            Self::Yellow => "Yellow",
            Self::Green => "Green",
            Self::Mint => "Mint",
            Self::Teal => "Teal",
            Self::Cyan => "Cyan",
            Self::Blue => "Blue",
            Self::Indigo => "Indigo",
            Self::Purple => "Purple",
            Self::Pink => "Pink",
            Self::Brown => "Brown",
            Self::Gray => "Gray",
        }
    }

    /// For whatever is filled with it, such as an icon, a calendar or the bar of a chart. Words on it need a look at how well
    /// they can be read.
    pub const fn fill(self, dark: bool) -> u32 {
        let [light, night] = match self {
            Self::Red => [0xff383c, 0xff4245],
            Self::Orange => [0xff8d28, 0xff9230],
            Self::Yellow => [0xffcc00, 0xffd600],
            Self::Green => [0x34c759, 0x30d158],
            Self::Mint => [0x00c8b3, 0x00dac3],
            Self::Teal => [0x00c3d0, 0x00d2e0],
            Self::Cyan => [0x00c0e8, 0x3cd3fe],
            Self::Blue => [0x0088ff, 0x0091ff],
            Self::Indigo => [0x6155f5, 0x6d7cff],
            Self::Purple => [0xcb30e0, 0xdb34f2],
            Self::Pink => [0xff2d55, 0xff375f],
            Self::Brown => [0xac7f5e, 0xb78a66],
            Self::Gray => [0x8e8e93, 0x8e8e93],
        };
        if dark { night } else { light }
    }

    /// For words, thin lines and small signs on a page. These are the ones that Apple uses for people who want more contrast.
    pub const fn ink(self, dark: bool) -> u32 {
        let [light, night] = match self {
            Self::Red => [0xe9152d, 0xff6165],
            Self::Orange => [0xc55300, 0xffa056],
            Self::Yellow => [0xa16a00, 0xfedf43],
            Self::Green => [0x008932, 0x4ad968],
            Self::Mint => [0x008575, 0x54dfcb],
            Self::Teal => [0x008198, 0x3bddec],
            Self::Cyan => [0x007eae, 0x6dd9ff],
            Self::Blue => [0x1e6ef4, 0x5cb8ff],
            Self::Indigo => [0x564ade, 0xa7aaff],
            Self::Purple => [0xb02fc2, 0xea8dff],
            Self::Pink => [0xe7124d, 0xff8ac4],
            Self::Brown => [0x956d51, 0xdba679],
            Self::Gray => [0x6c6c70, 0xaeaeb2],
        };
        if dark { night } else { light }
    }

    /// How it is written down where somebody picks it, such as for a calendar. Other programs know that, too.
    pub const fn hex(self) -> &'static str {
        match self {
            Self::Red => "#FF383C",
            Self::Orange => "#FF8D28",
            Self::Yellow => "#FFCC00",
            Self::Green => "#34C759",
            Self::Mint => "#00C8B3",
            Self::Teal => "#00C3D0",
            Self::Cyan => "#00C0E8",
            Self::Blue => "#0088FF",
            Self::Indigo => "#6155F5",
            Self::Purple => "#CB30E0",
            Self::Pink => "#FF2D55",
            Self::Brown => "#AC7F5E",
            Self::Gray => "#8E8E93",
        }
    }

    /// Which one was written down, if it is one of these.
    pub fn written(hex: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|hue| hue.hex().eq_ignore_ascii_case(hex))
    }
}

/// The colors to choose from for what one can press and what is selected. They are not the system colors, also on a Mac.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Accent {
    Blue,
    Purple,
    Pink,
    Red,
    Orange,
    Yellow,
    Green,
    Graphite,
}

impl Accent {
    /// In the order of the settings of macOS.
    pub const ALL: [Self; 8] =
        [Self::Blue, Self::Purple, Self::Pink, Self::Red, Self::Orange, Self::Yellow, Self::Green, Self::Graphite];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Blue => "Blue",
            Self::Purple => "Purple",
            Self::Pink => "Pink",
            Self::Red => "Red",
            Self::Orange => "Orange",
            Self::Yellow => "Yellow",
            Self::Green => "Green",
            Self::Graphite => "Graphite",
        }
    }

    pub const fn color(self) -> u32 {
        match self {
            Self::Blue => 0x007aff,
            Self::Purple => 0x953d96,
            Self::Pink => 0xf74f9e,
            Self::Red => 0xe0383e,
            Self::Orange => 0xf7821b,
            Self::Yellow => 0xffc725,
            Self::Green => 0x63ba46,
            Self::Graphite => 0x989899,
        }
    }
}

/// What things lie on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Greys {
    /// A window, beside its page: sidebars and tabs.
    pub window: u32,
    /// Where people read and work.
    pub page: u32,
    /// What floats in front, such as a menu.
    pub flyout: u32,
}

impl Greys {
    pub const fn of(dark: bool) -> Self {
        match dark {
            true => Self { window: 0x252526, page: 0x1e1e1e, flyout: 0x323234 },
            false => Self { window: 0xededee, page: 0xffffff, flyout: 0xfcfcfc },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_down_is_the_color() {
        for hue in Hue::ALL {
            assert_eq!(hue.hex(), format!("#{:06X}", hue.fill(false)), "{}", hue.name());
            assert_eq!(Hue::written(&hue.hex().to_lowercase()), Some(hue));
        }
        assert_eq!(Hue::written("#123456"), None);
    }
}
