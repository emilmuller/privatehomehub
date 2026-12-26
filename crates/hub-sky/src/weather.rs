/// The weather, all from 0 to 1 unless it says something else.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Weather {
    /// How much of the sky the clouds below 2 km cover, those up to 5 km, and those above.
    pub low: f32,
    pub middle: f32,
    pub high: f32,
    /// Millimetres in an hour.
    pub rain: f32,
    /// The same, as water.
    pub snow: f32,
    pub fog: f32,
    pub thunder: f32,
    /// Metres in a second.
    pub wind: f32,
    /// Where it comes from, in degrees clockwise from north.
    pub wind_from: f32,
    /// How strong the northern or southern lights are. They only show in the dark.
    pub aurora: f32,
}

impl Weather {
    /// What it is like on the way from this to another one. `far` goes from 0 to 1.
    pub fn towards(self, other: Self, far: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * far;
        let turn = (other.wind_from - self.wind_from + 180.).rem_euclid(360.) - 180.;
        Self {
            low: mix(self.low, other.low),
            middle: mix(self.middle, other.middle),
            high: mix(self.high, other.high),
            rain: mix(self.rain, other.rain),
            snow: mix(self.snow, other.snow),
            fog: mix(self.fog, other.fog),
            thunder: mix(self.thunder, other.thunder),
            wind: mix(self.wind, other.wind),
            wind_from: (self.wind_from + turn * far).rem_euclid(360.),
            aurora: mix(self.aurora, other.aurora),
        }
    }

    /// Whether nobody could tell the two from each other.
    pub fn looks_like(&self, other: &Self) -> bool {
        let parts = |it: &Self| [it.low, it.middle, it.high, it.rain, it.snow, it.fog, it.thunder, it.aurora];
        let is_close = |(a, b): (f32, f32)| (a - b).abs() < 0.02;
        let turn = (other.wind_from - self.wind_from + 180.).rem_euclid(360.) - 180.;
        parts(self).into_iter().zip(parts(other)).all(is_close)
            && (self.wind - other.wind).abs() < 0.5
            && turn.abs() < 5.
    }

    /// Whether something falls down, which needs more pictures in a second than clouds do.
    pub fn falls(&self) -> bool {
        self.rain > 0.02 || self.snow > 0.02
    }
}
