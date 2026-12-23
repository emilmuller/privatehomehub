//! Colours by name. They hold their own against each other for people who see fewer colours, by day and by night.

use gpui_kit::{Hsla, rgb};
use hub_client::protocol::screens::Color;
use hub_ui::Style;

pub fn paint(color: Color, style: &Style) -> Hsla {
    let (day, night) = match color {
        Color::Blue => (0x257de0, 0x338ced),
        Color::Orange => (0xf47230, 0xe76624),
        Color::Teal => (0x00b894, 0x00a888),
        Color::Yellow => (0xf2a600, 0xd28e05),
        Color::Pink => (0xee7fac, 0xe24d8b),
        Color::Green => (0x008a17, 0x0aac23),
        Color::Purple => (0x6a4ce2, 0x9887ef),
        Color::Red => (0xec4647, 0xeb6263),
        Color::Gray => (0x7b8195, 0x9198b0),
    };
    rgb(if style.dark { night } else { day }).into()
}

/// The colours of several series that have none of their own. In this order, neighbours never look alike.
const ORDER: [Color; 8] =
    [Color::Blue, Color::Orange, Color::Teal, Color::Yellow, Color::Pink, Color::Green, Color::Purple, Color::Red];

/// The colour of a series, where `of` is how many there are.
pub fn series(given: Option<Color>, number: usize, of: usize, style: &Style) -> Hsla {
    match given {
        Some(color) => paint(color, style),
        None if of == 1 => style.colors.accent,
        // There is no ninth colour that could be told from the others.
        None => paint(ORDER.get(number).copied().unwrap_or(Color::Gray), style),
    }
}

/// The colour as text on glass, which has to be easier to read.
pub fn ink(color: Color, style: &Style) -> Hsla {
    let color = paint(color, style);
    if style.dark {
        Hsla { l: (color.l + 0.11).min(0.82), ..color }
    } else {
        Hsla { l: (color.l - 0.16).max(0.24), ..color }
    }
}
