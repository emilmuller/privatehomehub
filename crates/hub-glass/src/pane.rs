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
    pub shadow: Shadow,
    pub light: Light,
}

impl Glass {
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
    /// What is behind the window. Whoever puts the screen together has made it soft and bent already, so this only adds
    /// the tint and the light, and costs as little as `Nothing`.
    Screen,
}

/// The round edge of a pane. Its shape alone decides how far it bends the light that comes through, as with real glass:
/// a lot where it begins and is steep, and not at all where it is flat.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Edge {
    /// How far the round part reaches.
    pub width: f32,
    /// How much higher the flat middle is than where the edge begins.
    pub height: f32,
    /// How far what is behind the glass is from where the edge begins.
    pub base: f32,
    /// How much more the glass slows down blue light than red. That takes the colours of light apart. For a window it is
    /// about 0.01, and for a prism 0.05.
    pub apart: f32,
    /// How much it shines, from 0 to 1.
    pub shine: f32,
    /// How much of the sky above it reflects, from 0 to 1.
    pub sky: f32,
}

impl Edge {
    /// The same in glass that is this many times as large.
    pub fn times(self, scale: f32) -> Self {
        Self { width: self.width * scale, height: self.height * scale, base: self.base * scale, ..self }
    }

    /// How far light moves towards the middle that comes through `far` from where the edge begins, in glass that slows it
    /// down by `index`. The same as in `glass.wgsl`, for whoever has to bend something without that shader.
    ///
    /// The surface is a parabola. One that begins upright shows what is behind it upside down there, and people take that
    /// for a reflection of something that is not where they see it.
    pub fn bend(&self, far: f32, index: f32) -> f32 {
        let left = 1. - (far / self.width.max(0.001)).clamp(0., 1.);
        let falls = (2. * self.height / self.width.max(0.001) * left).atan();
        (self.base + self.height * (1. - left * left)) * (falls - (falls.sin() / index).asin()).tan()
    }
}

/// How much glass slows down light.
pub const INDEX: f32 = 1.5;

/// What the frosted part of a pane does to what is behind it. Words are read by light and dark, so there a pane has to be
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

    /// What is left of it right at the edge. Goes with `CALM_AT_EDGE` in `glass.wgsl`.
    pub fn at_edge(&self) -> Self {
        const CALM_AT_EDGE: f32 = 0.6;
        let less = |whole: f32, calm: f32| whole + (calm - whole) * CALM_AT_EDGE;
        let light = less(1., self.light);
        // What is held back goes along with `1 - light`, so it is as far from black as before.
        Self { light, color: self.color.map(|color| less(1., color)), toward: self.toward }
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
        Self {
            place,
            clip,
            corners: glass.corners,
            tint: glass.tint,
            ground: glass.ground,
            tone: [most, least, through.light, halved(glass.blur)],
            through: [through.color[0], through.color[1], through.color[2], through.toward],
            edge: [edge.width.max(0.001), edge.height, edge.base, edge.shine],
            shadow: [down, blur.max(0.001), dark, glass.outline],
            light: [at[0], at[1], reach, bright],
            glow: [color[0], color[1], color[2], opacity],
            unit: [glass.unit, glass.behind as u8 as f32, edge.apart, edge.sky],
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
        // The edge of something very small can show what is beyond its other end.
        let over = (self.edge[1] + self.edge[2] - self.edge[0]).max(0.) + 1.;
        [left.max(clip[0]) - over, top.max(clip[1]) - over, right.min(clip[2]) + over, bottom.min(clip[3]) + over]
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

    /// The edge of a window in the app, with 1.5 pixels for each unit.
    #[test]
    fn a_thick_edge_is_a_lens_and_turns_nothing_over() {
        let edge = Edge { width: 39., height: 15., base: 75., ..Edge::default() };
        for index in [INDEX - 0.03, INDEX, INDEX + 0.03] {
            let shows = |far: f32| far + edge.bend(far, index);
            assert!(shows(0.) > 10. && (shows(39.) - 39.).abs() < 0.01);
            for step in 0..390 {
                let [from, to] = [step, step + 1].map(|step| shows(step as f32 / 10.));
                assert!((0.02..0.1).contains(&(to - from)), "at {} it goes from {from} to {to}", step as f32 / 10.);
            }
        }
    }

    #[test]
    fn the_edge_is_between_nothing_and_the_middle() {
        let through = Through { light: 0.4, color: [0.9, 0.6, 1.1], toward: 0.2 };
        let color = [0.3, 0.5, 0.2];
        for (part, (edge, middle)) in through.at_edge().of(color).into_iter().zip(through.of(color)).enumerate() {
            assert!((edge - (color[part] + 0.6 * (middle - color[part]))).abs() < 1e-5);
        }
    }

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
