//! How one thing in a design is meant to look, while its classes and styles are read.

use hub_protocol::design::{Align, Amount, Fill, Ink, Length, Node, Paint, Shadow, Tone, Type};

use crate::values::stops;

/// How the things in a box relate to each other, which decides how words between them are read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Display {
    /// One below the other, with words and what is among them in lines.
    #[default]
    Block,
    /// Part of a line, but a box of its own there.
    InlineBlock,
    /// Every one of them has a place of its own.
    Flex,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Direction {
    Line(f32),
    Round([f32; 2]),
    Around(f32),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Leading {
    Times(f32),
    Points(f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Case {
    Upper,
    Lower,
    Title,
    AsIs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marker {
    Dot,
    Number,
}

/// A column of a grid that does not only repeat the same one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Track {
    Points(f32),
    Share(f32),
    Auto,
}

type ColorAt = (Option<Ink>, Option<f32>);

#[derive(Debug, Clone, Default)]
pub struct Look {
    pub node: Node,
    pub display: Display,
    pub direction: Option<Direction>,
    /// `from`, `via` and `to`.
    pub colors: [ColorAt; 3],
    pub leading: Option<Leading>,
    pub case: Option<Case>,
    pub marker: Option<Marker>,
    /// Room between things next to each other and below each other, which can also be less than nothing.
    pub space: [f32; 2],
    /// Lines between things next to each other and below each other.
    pub divide: [f32; 2],
    pub divide_color: Option<Ink>,
    pub ring: Option<f32>,
    pub ring_color: Option<Ink>,
    pub shadow_color: Option<Ink>,
    /// The words are filled with what is behind them.
    pub through_words: bool,
    /// How far it is moved, where 100% is its own size.
    pub shift: [Option<Length>; 2],
    pub layer: i32,
    pub tracks: Vec<Track>,
    /// Fill and line, for shapes.
    pub fill: Option<Ink>,
    pub stroke: Option<Ink>,
    pub stroke_width: Option<f32>,
}

impl Look {
    /// Puts together what several classes say about one thing.
    pub fn finish(&mut self) {
        let paint = &mut self.node.paint;
        let colors: Vec<(Ink, Option<f32>)> =
            self.colors.iter().filter_map(|(ink, at)| ink.map(|ink| (ink, *at))).collect();
        if let (Some(direction), false) = (self.direction, colors.is_empty()) {
            let mut colors = colors;
            if colors.len() == 1 {
                // `from-blue-500` alone fades to nothing.
                let nothing = Ink { tone: Tone::Same, opacity: 0. };
                if self.colors[0].0.is_some() {
                    colors.push((nothing, None))
                } else {
                    colors.insert(0, (nothing, None))
                }
            }
            let stops = stops(&colors);
            paint.back = Some(match direction {
                Direction::Line(angle) => Fill::Line { angle, stops },
                Direction::Round(at) => Fill::Round { at, stops },
                Direction::Around(angle) => Fill::Around { angle, stops },
            });
        }
        if self.through_words {
            // The first color has to do, because an app paints words in one.
            paint.color = match paint.back.take() {
                Some(Fill::Line { stops, .. } | Fill::Round { stops, .. } | Fill::Around { stops, .. }) => {
                    stops.first().map(|stop| stop.ink)
                }
                Some(Fill::Plain(ink)) => Some(ink),
                None => None,
            };
        }
        if let Some(ink) = self.shadow_color {
            for shadow in &mut paint.shadows {
                shadow.ink = Some(ink);
            }
        }
        if let Some(width) = self.ring {
            let ink = self.ring_color.unwrap_or(Ink::role(hub_protocol::design::Role::Accent));
            paint.shadows.push(Shadow { offset: [0.; 2], blur: 0., spread: width, ink: Some(ink), inside: false });
        }
    }
}

/// Says over `under` what is different.
pub fn merge(under: &mut Paint, over: Paint) {
    let Paint { back, color, border, border_color, dashed, radius, shadows, opacity, blur, moved, underline } = over;
    under.back = back.or(under.back.take());
    under.color = color.or(under.color);
    under.border_color = border_color.or(under.border_color);
    under.opacity = opacity.or(under.opacity);
    under.blur = blur.or(under.blur);
    under.dashed |= dashed;
    under.underline |= underline;
    if border != [0.; 4] {
        under.border = border;
    }
    if radius != [0.; 4] {
        under.radius = radius;
    }
    if moved != [0.; 2] {
        under.moved = moved;
    }
    if !shadows.is_empty() {
        under.shadows = shadows;
    }
}

/// What words inherit from the boxes around them, as far as the hub has to know it.
#[derive(Debug, Clone, Copy)]
pub struct Inherited {
    pub size: f32,
    pub leading: Option<Leading>,
    pub case: Case,
    pub align: Align,
}

impl Default for Inherited {
    fn default() -> Self {
        Self { size: crate::BODY, leading: None, case: Case::AsIs, align: Align::Start }
    }
}

impl Inherited {
    /// For what is in a box with this look. Also works out how high its lines are.
    pub fn inside(self, look: &mut Look) -> Self {
        let text: &mut Type = &mut look.node.text;
        let size = text.size.unwrap_or(self.size);
        let leading = look.leading.or(if text.line.is_some() { None } else { self.leading });
        if look.leading.is_some() || text.size.is_some() && text.line.is_none() {
            let times = match leading {
                Some(Leading::Points(points)) => points / size,
                Some(Leading::Times(times)) => times,
                // Large words stand closer.
                None => (1.5 - (size - 16.).max(0.) * 0.014).max(1.05),
            };
            text.line = Some(size * times);
        }
        Self {
            size,
            leading: look.leading.or(self.leading),
            case: look.case.unwrap_or(self.case),
            align: text.align.unwrap_or(self.align),
        }
    }
}

impl Case {
    pub fn of(self, text: &str) -> String {
        match self {
            Self::AsIs => text.to_owned(),
            Self::Upper => text.to_uppercase(),
            Self::Lower => text.to_lowercase(),
            Self::Title => {
                let mut begins = true;
                let each = text.chars().flat_map(|letter| {
                    let large = begins && letter.is_alphabetic();
                    begins = letter.is_whitespace() || begins && !letter.is_alphanumeric();
                    if large { letter.to_uppercase().collect::<Vec<_>>() } else { vec![letter] }
                });
                each.collect()
            }
        }
    }
}

pub fn always(length: Option<Length>) -> Option<f32> {
    match length? {
        Length::Points(Amount::Always(points)) => Some(points),
        _ => None,
    }
}
