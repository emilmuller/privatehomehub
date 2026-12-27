//! What a box looks like at one moment, and how it gets from one look to the next.
//!
//! Whatever changes, because somebody pressed something, because the data is different or because the pointer is over it,
//! gets there in a moment instead of at once. Nobody who designs something has to ask for that.

use std::time::Duration;

use gpui_kit::Hsla;
use hub_design::{Rgba, Scheme};
use hub_tasks::Instant;
use hub_ui::{Style, motion::ease};

/// For what follows the pointer.
pub const QUICK: Duration = Duration::from_millis(110);
/// For what has other data than before.
pub const GENTLE: Duration = Duration::from_millis(340);

pub fn hsla(color: Rgba) -> Hsla {
    let [r, g, b, a] = color.0;
    gpui_kit::Rgba { r, g, b, a }.into()
}

pub fn rgba(color: Hsla) -> Rgba {
    let gpui_kit::Rgba { r, g, b, a } = color.to_rgb();
    Rgba([r, g, b, a])
}

/// The colors that a design can use, in the theme that the app wears.
pub fn scheme(style: &Style) -> Scheme {
    let c = &style.colors;
    let page = rgba(c.pane).over(rgba(c.window));
    Scheme {
        dark: style.dark,
        text: rgba(c.text),
        quiet: rgba(c.text_secondary),
        faint: rgba(c.text_tertiary),
        accent: rgba(c.accent_ground),
        on_accent: rgba(c.on_accent),
        accent_text: rgba(c.accent_text),
        selected: rgba(c.selected),
        page,
        card: rgba(c.card).over(page),
        subtle: rgba(c.subtle_hover),
        track: rgba(c.text).faded(if style.dark { 0.13 } else { 0.09 }),
        line: rgba(c.divider),
        critical: rgba(c.critical),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Measure {
    Auto,
    Points(f32),
    Share(f32),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Back {
    Plain(Rgba),
    /// From one color to another, in this direction.
    Line(f32, [(Rgba, f32); 2]),
}

impl Back {
    pub const NONE: Self = Self::Plain(Rgba([0.; 4]));
}

/// Everything about a box that can change little by little.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub back: Back,
    pub edge: Rgba,
    /// Of each span of the words in it, or of its icon.
    pub inks: Vec<Rgba>,
    pub opacity: f32,
    /// How much of the light that shows that something can be pressed.
    pub film: f32,
    pub moved: [f32; 2],
    pub border: [f32; 4],
    pub radius: [f32; 4],
    /// Width, height, the four edges and the basis.
    pub measures: [Option<Measure>; 7],
    pub grow: f32,
    pub turned: f32,
}

fn number(from: f32, to: f32, share: f32) -> f32 {
    from + (to - from) * share
}

fn numbers<const N: usize>(from: [f32; N], to: [f32; N], share: f32) -> [f32; N] {
    std::array::from_fn(|index| number(from[index], to[index], share))
}

/// The more see-through a color is, the less it counts.
pub fn color(from: Rgba, to: Rgba, share: f32) -> Rgba {
    let ([.., a], [.., b]) = (from.0, to.0);
    let alpha = number(a, b, share);
    if alpha <= 0. {
        return Rgba([0.; 4]);
    }
    let mut mixed = [alpha; 4];
    for (part, sum) in mixed.iter_mut().take(3).enumerate() {
        *sum = number(from.0[part] * a, to.0[part] * b, share) / alpha;
    }
    Rgba(mixed)
}

fn back(from: &Back, to: &Back, share: f32) -> Back {
    let stops = |from: [(Rgba, f32); 2], to: [(Rgba, f32); 2]| {
        std::array::from_fn(|at| (color(from[at].0, to[at].0, share), number(from[at].1, to[at].1, share)))
    };
    match (from, to) {
        (Back::Plain(from), Back::Plain(to)) => Back::Plain(color(*from, *to, share)),
        (Back::Line(from, a), Back::Line(to, b)) => Back::Line(number(*from, *to, share), stops(*a, *b)),
        (Back::Plain(from), Back::Line(angle, b)) => Back::Line(*angle, stops([(*from, 0.), (*from, 1.)], *b)),
        (Back::Line(angle, a), Back::Plain(to)) => Back::Line(*angle, stops(*a, [(*to, 0.), (*to, 1.)])),
    }
}

impl Look {
    fn between(&self, to: &Self, share: f32) -> Self {
        let measure = |from: Option<Measure>, to: Option<Measure>| match (from, to) {
            (Some(Measure::Points(from)), Some(Measure::Points(to))) => Some(Measure::Points(number(from, to, share))),
            (Some(Measure::Share(from)), Some(Measure::Share(to))) => Some(Measure::Share(number(from, to, share))),
            _ => to,
        };
        Self {
            back: back(&self.back, &to.back, share),
            edge: color(self.edge, to.edge, share),
            inks: if self.inks.len() == to.inks.len() {
                self.inks.iter().zip(&to.inks).map(|(from, to)| color(*from, *to, share)).collect()
            } else {
                to.inks.clone()
            },
            opacity: number(self.opacity, to.opacity, share),
            film: number(self.film, to.film, share),
            moved: numbers(self.moved, to.moved, share),
            border: to.border,
            radius: numbers(self.radius, to.radius, share),
            measures: std::array::from_fn(|index| measure(self.measures[index], to.measures[index])),
            grow: number(self.grow, to.grow, share),
            turned: number(self.turned, to.turned, share),
        }
    }
}

/// On its way from one look to another.
pub struct Change<T> {
    from: T,
    pub to: T,
    begun: Instant,
    lasts: Duration,
    /// When it was drawn last, to forget what is not there any more.
    pub round: u64,
}

impl<T: Clone + PartialEq> Change<T> {
    pub fn still(look: T, round: u64) -> Self {
        Self { from: look.clone(), to: look, begun: Instant::now(), lasts: Duration::ZERO, round }
    }

    pub fn from(from: T, to: T, lasts: Duration, round: u64) -> Self {
        Self { from, to, begun: Instant::now(), lasts, round }
    }

    /// It is still there.
    pub fn seen(self, round: u64) -> Self {
        Self { round, ..self }
    }

    /// How far it is, from 0 to 1.
    pub fn share(&self) -> f32 {
        if self.lasts.is_zero() || self.from == self.to {
            return 1.;
        }
        ease((self.begun.elapsed().as_secs_f32() / self.lasts.as_secs_f32()).min(1.))
    }

    pub fn ends(&self) -> (&T, &T) {
        (&self.from, &self.to)
    }
}

impl Change<Look> {
    /// What it looks like right now, and whether it is still on its way.
    pub fn now(&self) -> (Look, bool) {
        let share = self.share();
        if share >= 1. { (self.to.clone(), false) } else { (self.from.between(&self.to, share), true) }
    }
}
