/// What stands behind the sign-in, and behind Home as long as there is no photo of the family.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Scene {
    /// Nothing. The app is as plain as the others on this computer.
    #[default]
    None,
    /// The earth from space, as it is right now.
    Earth,
    /// The moon, where the sun is low and every crater throws a shadow.
    Moon,
    /// Mars, as the sun shines on it right now.
    Mars,
    /// Somewhere on earth, as a camera saw it.
    Photo(Photo),
}

impl Scene {
    /// Whether something falls in it, so that a slow picture would show.
    pub fn is_lively(&self) -> bool {
        matches!(self, Self::Photo(Photo { snows: true, .. }))
    }
}

/// A photograph in which only that moves what moved when it was taken.
///
/// Choose one that is calm and rather dark on the left, because words lie there, and that people may use without asking.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Photo {
    /// The name of its files in `hub-scenes`.
    pub name: &'static str,
    /// What has to be in every window, whatever its shape: how far to the right it is and how far down, from 0 to 1.
    pub focus: [f32; 2],
    pub air: Option<Air>,
    pub moves: Option<Moves>,
    /// How much its lamps flicker, from 0 to 1.
    pub lamps: f32,
    /// Whether snow falls in front of it.
    pub snows: bool,
}

/// What is in the sky, or between the trees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Air {
    NorthernLights,
    Clouds,
    Mist,
}

/// What gives way to the wind.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Moves {
    /// It begins this far down, from 0 to 1. The waves of a lake without wind are small, and 1 is a light breeze.
    Water {
        from: f32,
        waves: f32,
    },
    Leaves,
}
