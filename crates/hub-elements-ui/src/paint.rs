//! Colours by name: those of the system, as in the charts of macOS.

use gpui_kit::Hsla;
use hub_client::protocol::screens::Color;
use hub_colors::Hue;
use hub_ui::{Style, hue};

fn hue_of(color: Color) -> Hue {
    match color {
        Color::Blue => Hue::Blue,
        Color::Orange => Hue::Orange,
        Color::Teal => Hue::Teal,
        Color::Yellow => Hue::Yellow,
        Color::Pink => Hue::Pink,
        Color::Green => Hue::Green,
        Color::Purple => Hue::Purple,
        Color::Red => Hue::Red,
        Color::Gray => Hue::Gray,
    }
}

pub fn paint(color: Color, style: &Style) -> Hsla {
    hue(hue_of(color), style)
}

/// The colours of several series that have none of their own. In this order, neighbours never look alike, also not to people
/// who see red and green the same. Red itself is not here, because it is too close to pink.
const ORDER: [Color; 7] =
    [Color::Blue, Color::Orange, Color::Teal, Color::Pink, Color::Yellow, Color::Purple, Color::Green];

/// The colour of a series, where `of` is how many there are.
pub fn series(given: Option<Color>, number: usize, of: usize, style: &Style) -> Hsla {
    match given {
        Some(color) => paint(color, style),
        None if of == 1 => style.colors.accent,
        // There is no eighth colour that could be told from the others.
        None => paint(ORDER.get(number).copied().unwrap_or(Color::Gray), style),
    }
}

/// The colour for words, which have to be easier to read.
pub fn ink(color: Color, style: &Style) -> Hsla {
    style.colors.hue_text(hue_of(color))
}
