//! Our own icons. `drawings.txt` describes them on a grid of 24 by 24, and this draws one for an exact number of pixels on
//! the screen: edges and lines lie on whole pixels, and details that do not fit are left out. An icon that is only scaled
//! is blurred at most sizes.
//!
//! Every icon is drawn in lines that take the color of the text, with a detail in the accent color. That is for places next
//! to words: menus, buttons and lists. Things, such as a calendar, are also painted, for places where they are large and
//! stand for a part of the app or a window. All of them have the same few colors: blue in three depths, grey and white. Any
//! other color says something, so an icon has at most one of those.
//!
//! The hub knows them too, because the AI chooses icons for the screens that it makes.

mod app;
mod draw;
mod read;

use std::{
    collections::{BTreeSet, HashMap},
    sync::LazyLock,
};

pub use app::Look;
use draw::MIDDLE;
use read::{Icon, Icons, Point, Shape};

/// What to draw of an icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Layer {
    /// Painted in its own colors. An action has none, and is drawn in lines.
    Colors,
    /// All lines, for one color of your choice.
    Shape,
    /// The lines that take the color of the text.
    Ink,
    /// The lines that take the accent color. They belong on top of [`Self::Ink`].
    Accent,
    /// Only one of its painted shapes, for the second color of a [`Part`]. It lies in the middle, so that it can turn and
    /// grow around itself.
    Part(usize),
    /// The same shape once more, for the first color. It belongs on top of [`Self::Part`] and lets more and more of it
    /// through.
    PartLight(usize),
}

/// One shape of a painted icon, for a view that moves the shapes on their own. They come in the order in which they lie on
/// top of each other.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    /// The two colors it goes through, such as `#439cf0`.
    pub colors: [String; 2],
    /// Where its middle belongs, across and down from the middle of the icon. 0.5 is its edge.
    pub place: [f32; 2],
}

static ICONS: LazyLock<Icons> = LazyLock::new(|| read::icons(include_str!("drawings.txt")));

/// Our own name of an icon, for that name or for another word that means it, such as `shopping-cart` for `cart`.
pub fn find(word: &str) -> Option<&'static str> {
    ICONS.words.get(word).copied()
}

/// All names, in the order of the alphabet.
pub fn names() -> impl Iterator<Item = &'static str> {
    ICONS.icons.keys().copied()
}

fn icon(name: &str) -> Option<&'static Icon> {
    ICONS.icons.get(find(name)?)
}

/// Whether it can be painted in colors of its own.
pub fn is_thing(name: &str) -> bool {
    icon(name).is_some_and(Icon::has_colors)
}

/// Names of icons that share a word with this one, the closest first.
pub fn similar(word: &str) -> Vec<&'static str> {
    let parts =
        |word: &str| word.split('-').filter(|part| part.len() > 2).map(str::to_lowercase).collect::<BTreeSet<_>>();
    let wanted = parts(word);
    let mut best = HashMap::<&'static str, usize>::new();
    for (known, name) in &ICONS.words {
        let known = parts(known);
        let same = known.intersection(&wanted).count();
        if same > 0 {
            let score = same * 10 - known.len().min(9);
            best.entry(name).and_modify(|best| *best = score.max(*best)).or_insert(score);
        }
    }
    let mut best: Vec<_> = best.into_iter().collect();
    best.sort_by_key(|(name, score)| (usize::MAX - score, *name));
    best.into_iter().map(|(name, _)| name).collect()
}

/// Draws an icon as an SVG that is this many pixels wide and high on the screen. None if there is no such icon.
pub fn svg(name: &str, pixels: u32, layer: Layer) -> Option<String> {
    Some(draw::svg(icon(name)?, &ICONS.colors, pixels.max(1), layer))
}

/// Draws an icon as that of an app, as an SVG for a square of this many pixels. `air` is the part of the square that stays
/// free on each side, for the shadow of the tile. With 0 the tile fills all of it, and has none. Icons of things look best,
/// but all of them can be on a tile.
pub fn app_svg(name: &str, pixels: u32, look: Look, air: f32) -> Option<String> {
    Some(app::svg(icon(name)?, &ICONS, pixels.max(1), look, air))
}

/// The shapes of a painted icon, to draw with [`Layer::Part`] and [`Layer::PartLight`]. Empty for one that has only lines.
pub fn parts(name: &str) -> Vec<Part> {
    let shapes = icon(name).into_iter().flat_map(Icon::painted);
    let part = |(shape, color): (&Shape, &str)| {
        let Point { x, y } = shape.form.middle();
        Part { colors: ICONS.colors[color].both(), place: [x, y].map(|at| (at - MIDDLE) / (2. * MIDDLE)) }
    };
    shapes.map(part).collect()
}

/// A square picture in the form that Windows wants for an icon: a bitmap from the bottom to the top, with an empty mask from
/// the time before transparency. `rgba` has four bytes for each pixel.
pub fn windows_bitmap(size: u32, rgba: &[u8]) -> Vec<u8> {
    let mask = (size.div_ceil(32) * 4 * size) as usize;
    let mut bitmap = Vec::new();
    for number in [40, size, size * 2, 1 | 32 << 16, 0, size * size * 4 + mask as u32, 0, 0, 0, 0] {
        bitmap.extend(number.to_le_bytes());
    }
    for line in rgba.chunks_exact(size as usize * 4).rev() {
        bitmap.extend(line.chunks_exact(4).flat_map(|pixel| [pixel[2], pixel[1], pixel[0], pixel[3]]));
    }
    bitmap.resize(bitmap.len() + mask, 0);
    bitmap
}

#[cfg(test)]
mod tests {
    use hub_colors::Hue;

    use super::*;
    use crate::read::{Color, Paint};

    #[test]
    fn draws_every_icon_at_every_size() {
        for name in names() {
            for pixels in 8..=128 {
                for layer in [Layer::Colors, Layer::Shape, Layer::Ink, Layer::Accent, Layer::PartLight(0)] {
                    let svg = svg(name, pixels, layer).unwrap();
                    assert!(!svg.contains("NaN") && !svg.contains("inf"), "{name} at {pixels}: {svg}");
                }
            }
        }
    }

    #[test]
    fn has_lines_and_few_colors() {
        for (name, icon) in &ICONS.icons {
            assert!(icon.shapes.iter().any(|shape| !matches!(shape.paint, Paint::Color(_))), "{name} has no lines");
            let telling: BTreeSet<_> = icon
                .shapes
                .iter()
                .filter_map(|shape| match shape.paint {
                    Paint::Color(color @ ("amber" | "red" | "green")) => Some(color),
                    _ => None,
                })
                .collect();
            assert!(telling.len() < 2, "{name} has {telling:?}, and only one color may say something");
        }
        let painted: BTreeSet<_> = ICONS
            .icons
            .iter()
            .filter(|(name, _)| **name != "assistant")
            .flat_map(|(_, icon)| icon.painted())
            .map(|(_, color)| color)
            .collect();
        assert!(painted.len() <= 11, "a new color makes the whole set louder: {painted:?}");
    }

    /// A tile goes from light to dark, and its middle is the system color of the same name.
    #[test]
    fn tiles_have_the_colors_of_the_system() {
        let channels = |color: u32| [color >> 16 & 255, color >> 8 & 255, color & 255];
        let read = |hex: &str| channels(u32::from_str_radix(&hex[1..], 16).unwrap());
        for hue in Hue::ALL {
            let Color { from, to } = ICONS.tiles[hue.name().to_lowercase().as_str()];
            for ((from, to), system) in read(from).into_iter().zip(read(to)).zip(channels(hue.fill(false))) {
                assert!(
                    (from + to).div_ceil(2).abs_diff(system) < 40,
                    "{} is too far from the system color",
                    hue.name()
                );
            }
        }
    }

    #[test]
    fn yellow_is_never_next_to_blue() {
        let colors = |shapes: &[Shape]| {
            let color = |shape: &Shape| match shape.paint {
                Paint::Color(color) => Some(color),
                _ => None,
            };
            shapes.iter().filter_map(color).collect::<BTreeSet<_>>()
        };
        for (name, icon) in &ICONS.icons {
            let app = icon.app.as_ref();
            let tile = app.map(|app| app.tile);
            for (colors, tile) in
                [(colors(&icon.shapes), None), (app.map(|app| colors(&app.shapes)).unwrap_or_default(), tile)]
            {
                let is_blue = ["blue", "deep", "sky"].iter().any(|blue| colors.contains(blue))
                    || matches!(tile, Some("day" | "blue" | "cyan" | "teal" | "indigo" | "night"));
                assert!(!(is_blue && colors.contains("amber")), "{name}: {colors:?} on {tile:?}");
            }
        }
    }

    #[test]
    fn every_thing_is_an_app() {
        for (name, icon) in &ICONS.icons {
            assert!(icon.app.is_some() || !icon.has_colors(), "{name} has no tile");
            for look in [Look::Default, Look::Dark, Look::Clear, Look::Tinted([0, 136, 255])] {
                for (pixels, air) in [(1, 0.), (16, 0.), (24, 0.), (43, 0.), (48, 0.045), (256, 0.1)] {
                    let svg = app_svg(name, pixels, look, air).unwrap();
                    assert!(!svg.contains("NaN") && !svg.contains("inf"), "{name} at {pixels}: {svg}");
                }
            }
        }
    }

    #[test]
    fn takes_an_icon_apart() {
        let parts = parts("assistant");
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[0].colors, ["#58a6ff", "#6a35f2"]);
        assert!(parts[0].place[0] > 0. && parts[1].place.iter().all(|place| (-0.5..0.).contains(place)));
        let drawn = |layer| svg("assistant", 32, layer).unwrap().matches("<path").count();
        assert_eq!((drawn(Layer::Part(0)), drawn(Layer::PartLight(2)), drawn(Layer::Part(3))), (1, 1, 0));
    }

    #[test]
    fn finds_icons_by_other_words() {
        assert_eq!(find("shopping-cart"), Some("cart"));
        assert_eq!(find("cart"), Some("cart"));
        assert_eq!(find("nothing-like-it"), None);
        assert!(similar("shopping-trolley").contains(&"cart"));
    }
}
