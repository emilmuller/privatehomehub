//! What a pane is made of, in our words and in those of the shader.

use std::hash::{DefaultHasher, Hash, Hasher};

use bytemuck::{Pod, Zeroable};

use crate::blur::halved;

/// How a pane looks, whatever its size and wherever it is. Lengths are in pixels of the screen, colours are red, green,
/// blue and alpha from 0 to 1, not multiplied with each other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glass {
    pub behind: Behind,
    /// Pixels for each unit of length, for lines that are as thin on every screen.
    pub unit: f32,
    /// The radius of each corner: upper left, upper right, lower right, lower left.
    pub corners: [f32; 4],
    /// How soft what is behind becomes, as the standard deviation of a blur.
    pub blur: f32,
    pub tint: [f32; 4],
    /// What is behind it where the window has nothing, such as in a menu that reaches beyond the window.
    pub ground: [f32; 4],
    pub range: Range,
    pub through: Through,
    pub edge: Edge,
    /// How dark the thin line around the glass is, which it needs in front of something as light as itself.
    pub outline: f32,
    /// How dark that line is at the sides, where no light falls on the edge. It counts if it is darker than `outline`.
    pub sides: f32,
    pub shadow: Shadow,
    pub light: Light,
    pub arrow: Option<Arrow>,
}

impl Glass {
    /// The same this many times as large, for a pane that grows or shrinks as a whole. What is behind it stays as soft.
    pub fn times(self, scale: f32) -> Self {
        if scale == 1. {
            return self;
        }
        let times = |length: f32| length * scale;
        let Self { shadow, light, .. } = self;
        Self {
            corners: self.corners.map(times),
            edge: self.edge.times(scale),
            shadow: Shadow { down: times(shadow.down), blur: times(shadow.blur), ..shadow },
            light: Light { at: light.at.map(times), reach: times(light.reach), ..light },
            arrow: self.arrow.map(|arrow| arrow.times(scale)),
            ..self
        }
    }

    /// The same for two panes that are made of the same.
    pub fn fingerprint(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        bytemuck::bytes_of(&Pane::new(self, [0.; 4], [0.; 4], 1.)).hash(&mut hasher);
        hasher.finish()
    }
}

/// What one can see through a pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Behind {
    /// What the window has drawn before it.
    Drawn,
    /// Nothing. There is only its tint, with the light on its edge and its shadow, and nobody has to look at anything.
    /// That costs next to nothing, however large the pane is.
    Nothing,
}

/// The round edge of a pane. It bends the light that comes through as thick glass does whose edge is a quarter of a circle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edge {
    /// How far the round part reaches. It is narrower on a small pane, see `most`.
    pub width: f32,
    /// The most of the way from the edge to the middle that is round.
    pub most: f32,
    /// How far it moves light where the glass has a slope of 45 degrees. The thicker the glass, the farther. Thick glass
    /// shows what is further in at its edge. Glass that is hollow has less than 0 here and shows what is around it there,
    /// so what is behind it looks smaller.
    pub bends: f32,
    /// How much farther it moves blue light than red. That takes the colours of light apart.
    pub apart: f32,
    /// How much light it catches from above and from below, from 0 to 1.
    pub shine: f32,
}

impl Default for Edge {
    fn default() -> Self {
        Self { width: 0., most: 0.4, bends: 0., apart: 0., shine: 0. }
    }
}

impl Edge {
    /// The same in glass that is this many times as large.
    pub fn times(self, scale: f32) -> Self {
        Self { width: self.width * scale, bends: self.bends * scale, ..self }
    }
}

/// What a pane does to what is behind it. Words are read by light and dark, so there a pane has to be
/// calm. Colours can stay, and those are what tells people that they are looking through something.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Through {
    /// How much of the difference between light and dark is left.
    pub light: f32,
    /// How much of the colours, for red, green and blue. More than 1 makes them more vivid. Most of what people see as
    /// light is green, so a pane that has to stay dark holds green back and can have more of the others.
    pub color: [f32; 3],
    /// What everything gets closer to the less `light` there is, from 0 for black to 1 for white.
    pub toward: f32,
}

impl Through {
    /// Leaves everything as it is.
    pub const WHOLE: Self = Self { light: 1., color: [1.; 3], toward: 0. };

    /// All of light and dark, with colours that are this vivid.
    pub fn vivid(color: f32) -> Self {
        Self { color: [color; 3], ..Self::WHOLE }
    }

    /// What it makes of a colour.
    pub fn of(&self, color: [f32; 3]) -> [f32; 3] {
        let grey: f32 = color.iter().zip(LUMINANCE).map(|(part, share)| part * share).sum();
        let calm = self.toward + (grey - self.toward) * self.light;
        std::array::from_fn(|i| (calm + (color[i] - grey) * self.color[i]).clamp(0., 1.))
    }

    /// The same as numbers for someone who mixes colours: how much of each part goes into red, into green and into blue,
    /// and what is added to all three.
    pub fn mix(&self) -> ([[f32; 3]; 3], f32) {
        let into = |part: usize| {
            let own = |from| if from == part { self.color[part] } else { 0. };
            std::array::from_fn(|from| own(from) + LUMINANCE[from] * (self.light - self.color[part]))
        };
        ([0, 1, 2].map(into), self.toward * (1. - self.light))
    }
}

/// How bright red, green and blue are for people.
const LUMINANCE: [f32; 3] = [0.2126, 0.7152, 0.0722];

/// How much of the light behind the glass comes through, as relative luminance. It is what the contrast of words is
/// worked out from, so words that read well on both ends read well on everything.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Range {
    /// All of it.
    Whole,
    /// Never more than this, for light words.
    AtMost(f32),
    /// Never less than this, for dark words.
    AtLeast(f32),
}

/// The shadow of a pane. It is only around the glass, because one could see it through it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shadow {
    pub down: f32,
    pub blur: f32,
    /// How dark it is, from 0 to 1. Without this there is none.
    pub dark: f32,
}

/// Light that falls on the glass, such as under the pointer.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Light {
    /// Where, from the upper left corner of the pane.
    pub at: [f32; 2],
    pub reach: f32,
    /// From 0 to 1. Without this there is none.
    pub bright: f32,
    pub color: [f32; 3],
}

/// An arrow out of the edge of a pane, to what the pane belongs to. It is part of the glass, with the same line around it and
/// the same shadow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arrow {
    pub side: Side,
    /// How far along that edge its tip is, from the left or from the top. At the edge it is about two and a half times as
    /// wide as it is high, and there has to be room for that between the corners.
    pub at: f32,
    /// How far it reaches out.
    pub high: f32,
}

impl Arrow {
    /// The same on glass that is this many times as large.
    pub fn times(self, scale: f32) -> Self {
        Self { at: self.at * scale, high: self.high * scale, ..self }
    }
}

/// One of the edges of a pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Top,
    Right,
    Bottom,
    Left,
}

impl Side {
    /// Which way is out.
    fn out(self) -> [f32; 2] {
        match self {
            Self::Top => [0., -1.],
            Self::Right => [1., 0.],
            Self::Bottom => [0., 1.],
            Self::Left => [-1., 0.],
        }
    }
}

/// One pane in one frame, as the shader wants it. Goes with `Pane` in `glass.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct Pane {
    pub(crate) place: [f32; 4],
    clip: [f32; 4],
    corners: [f32; 4],
    tint: [f32; 4],
    ground: [f32; 4],
    tone: [f32; 4],
    through: [f32; 4],
    edge: [f32; 4],
    shadow: [f32; 4],
    light: [f32; 4],
    glow: [f32; 4],
    unit: [f32; 4],
    arrow: [f32; 4],
    pub(crate) room: [f32; 4],
}

impl Pane {
    /// `place` and `clip` are left, top, right and bottom. `opacity` is how much there is of the glass while it comes or
    /// goes.
    pub fn new(glass: &Glass, place: [f32; 4], clip: [f32; 4], opacity: f32) -> Self {
        let (most, least) = match glass.range {
            Range::Whole => (1., 0.),
            Range::AtMost(most) => (most, 0.),
            Range::AtLeast(least) => (1., least),
        };
        let Shadow { down, blur, dark } = glass.shadow;
        let Light { at, reach, bright, color } = glass.light;
        let (edge, through) = (glass.edge, glass.through);
        let arrow = glass.arrow.map_or([0.; 4], |Arrow { side, at, high }| {
            let out = side.out();
            [at, high, out[0], out[1]]
        });
        Self {
            place,
            clip,
            corners: glass.corners,
            tint: glass.tint,
            ground: glass.ground,
            tone: [most, least, through.light, halved(glass.blur)],
            through: [through.color[0], through.color[1], through.color[2], through.toward],
            edge: [edge.width.max(0.001), edge.bends, edge.most, edge.shine],
            shadow: [down, blur.max(0.001), dark, glass.outline],
            light: [at[0], at[1], reach, bright],
            glow: [color[0], color[1], color[2], opacity],
            unit: [glass.unit, glass.behind as u8 as f32, edge.apart, glass.sides],
            arrow,
            room: [0.; 4],
        }
    }

    pub(crate) fn sees_through(&self) -> bool {
        self.unit[1] == Behind::Drawn as u8 as f32
    }

    /// The same where nobody can look at what is behind it.
    #[cfg(not(windows))]
    pub(crate) fn solid(mut self) -> Self {
        if self.sees_through() {
            let share = self.tint[3];
            self.tint = std::array::from_fn(|i| self.ground[i] + (self.tint[i] - self.ground[i]) * share);
            self.tint[3] = 1.;
            self.unit[1] = Behind::Nothing as u8 as f32;
        }
        self
    }

    /// How many times what is behind has to be halved for this pane.
    pub(crate) fn halves(&self) -> usize {
        self.tone[3].ceil() as usize
    }

    /// The part of the window that can be seen through it, as left, top, right and bottom.
    pub(crate) fn sees(&self) -> [f32; 4] {
        let ([left, top, right, bottom], clip) = (self.place, self.clip);
        // The edge of glass shows what is behind its middle, and nothing beyond its other end. That of hollow glass shows
        // what is around it, as far as the shader has it bend at most. An arrow has something behind it as well.
        let around = 1. + (-self.edge[1]).max(0.) * 2.8 + self.arrow[1];
        let start = |side: f32, clip: f32| side.max(clip) - around;
        let end = |side: f32, clip: f32| side.min(clip) + around;
        [start(left, clip[0]), start(top, clip[1]), end(right, clip[2]), end(bottom, clip[3])]
    }
}

/// What a picture is made half as large from. Goes with `Step` in `glass.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct Step {
    pub size: [f32; 2],
    pub filled: [f32; 2],
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_numbers_of_what_comes_through_say_the_same() {
        let through = Through { light: 0.4, color: [0.9, 0.6, 1.1], toward: 1. };
        let (mix, more) = through.mix();
        for color in [[0.4, 0.5, 0.6], [0.7, 0.4, 0.5]] {
            let mixed = mix.map(|from| from.iter().zip(color).map(|(share, part)| share * part).sum::<f32>() + more);
            for (one, other) in mixed.into_iter().zip(through.of(color)) {
                assert!((one - other).abs() < 1e-5, "{color:?} becomes {mixed:?} and {:?}", through.of(color));
            }
        }
        assert_eq!(Through::WHOLE.of([0.2, 0.4, 0.6]).map(|part| (part * 100.).round()), [20., 40., 60.]);
    }
}
