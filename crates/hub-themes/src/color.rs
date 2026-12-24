use std::fmt;

/// Red, green and blue, such as `0x4c97f5`.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct Color(pub u32);

impl Color {
    /// Red, green and blue from 0 to 1, as a screen gets them.
    pub fn parts(self) -> [f32; 3] {
        [16, 8, 0].map(|shift| (self.0 >> shift & 0xff) as f32 / 255.)
    }

    /// The same as amounts of light, which can be added and mixed.
    pub fn light(self) -> [f32; 3] {
        self.parts().map(|part| part.powf(2.2))
    }
}

impl fmt::Debug for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:06x}", self.0)
    }
}
