//! What there is to see in a sky, and where it goes in the picture.

use hub_dates::{Stand, moon_stands, sun_stands};
use jiff::Timestamp;

use crate::View;

/// The height in radians at the top of the picture, as `view.wgsl` has it.
const HIGHEST: f64 = 1.15;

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

/// A part of the picture that is glass, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Glass {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    /// How round its corners are.
    pub round: f32,
}

/// One picture of a sky.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shot {
    pub size: (u32, u32),
    /// How many pixels a dot of the window has.
    pub scale: f32,
    /// Degrees north and east.
    pub place: (f64, f64),
    pub moment: Timestamp,
    pub weather: Weather,
    /// Seconds, for everything that moves by itself.
    pub life: f32,
    /// How far the clouds have come, in kilometres to the right and towards us.
    pub drift: [f32; 2],
    /// How far down the horizon is, from 0 to 1.
    pub horizon: f32,
    pub glass: Glass,
    /// How far words reach from the upper left, from 0 to 1 to the right and down. It gets darker behind them.
    pub words: Option<[f32; 2]>,
}

impl Shot {
    fn is_south(&self) -> bool {
        self.place.0 < 0.
    }

    /// How strong the northern lights are in the picture. None can be seen before it is dark.
    pub(crate) fn aurora(&self) -> f32 {
        let much = self.weather.aurora.clamp(0., 1.);
        if much < 0.02 {
            return 0.;
        }
        let height = sun_stands(self.moment, self.place.0, self.place.1).height as f32;
        much * (1. - smooth(-13., -6., height))
    }

    /// Which way the wind blows in the picture: to the right, and towards us. The picture looks south, or north for
    /// whoever lives south of the equator, because that is where the sun is.
    pub fn wind(&self) -> [f32; 2] {
        let (east, north) = (self.weather.wind_from.to_radians() + std::f32::consts::PI).sin_cos();
        let speed = self.weather.wind;
        if self.is_south() { [east * speed, -north * speed] } else { [-east * speed, north * speed] }
    }

    /// How much of the clouds has to be drawn anew after another picture, from 0 to 1.
    pub(crate) fn differs_from(&self, last: &Self) -> f32 {
        let hours = (self.moment.as_second() - last.moment.as_second()).abs() as f32 / 3600.;
        let far = (self.drift[0] - last.drift[0]).hypot(self.drift[1] - last.drift[1]);
        let same = self.place == last.place && self.horizon == last.horizon;
        if same { (0.12 + hours * 8. + far * 12.).min(1.) } else { 1. }
    }

    /// From where it comes up on one side to where it goes down on the other, and as high as it really is.
    fn place_of(&self, stand: Stand) -> [f32; 2] {
        let reach = stand.sets.clamp(20., 90.).to_radians().sin();
        // With words on the left, the sun and the moon keep more to the right.
        let (middle, wide) = if self.words.is_some() { (0.60, 0.36) } else { (0.5, 0.40) };
        let aside = wide * stand.past.to_radians().sin() / reach;
        let x = middle + if self.is_south() { -aside } else { aside };
        let height = stand.height.to_radians();
        let up = (height.abs() / HIGHEST).powf(1. / 1.3).copysign(height);
        [x.clamp(-0.4, 1.4) as f32, self.horizon * (1. - up as f32 * 0.94)]
    }

    pub(crate) fn view(&self, anew: f32) -> (View, [f32; 4]) {
        let (latitude, longitude) = self.place;
        let sun = sun_stands(self.moment, latitude, longitude);
        let moon = moon_stands(self.moment, latitude, longitude);
        let height = sun.height as f32;
        let night = 1. - smooth(-14., -5., height);
        let ([sun_x, sun_y], [moon_x, moon_y]) = (self.place_of(sun), self.place_of(moon.stand));
        let Weather { low, middle, high, rain, snow, fog, .. } = self.weather;
        let low = low.clamp(0., 1.);
        let [aside, _] = self.wind();
        let (flash_at, flash) = lightning(self.life, self.weather.thunder);
        let heavy = (much(rain + snow * 0.4) * 0.8 + self.weather.thunder * 0.5 + low * middle * 0.25).min(1.);
        let view = View {
            size: [self.size.0 as f32, self.size.1 as f32],
            horizon: self.horizon,
            dot: self.scale,
            life: self.life,
            anew,
            eye: eye(height),
            night,
            sun: [sun_x, sun_y, height.to_radians(), moon.leans.to_radians() as f32],
            moon: [moon_x, moon_y, moon.lit as f32, moon.lit_from.to_radians() as f32],
            clouds: [low, middle, high, heavy],
            drift: [-self.drift[0], self.drift[1], -self.drift[0] * 1.6, self.drift[1] * 1.6],
            falls: [much(rain), much(snow * 1.6), -(aside / 13.).clamp(-0.9, 0.9), (self.weather.wind / 12.).min(1.)],
            flash: [flash_at, flash, 0., fog.clamp(0., 1.)],
            glass: [self.glass.left, self.glass.top, self.glass.right, self.glass.bottom],
            round: self.glass.round,
            shade: if self.words.is_some() { 1. } else { 0. },
            words: self.words.unwrap_or_default(),
            aurora: [self.aurora(), 0., 0., 0.],
        };
        let sky = [turned(self.moment, longitude), latitude.to_radians() as f32, 0., 0.];
        (view, sky)
    }
}

/// How strong a shower looks: a drizzle can be seen, and a flood is not a hundred times as much.
fn much(millimetres: f32) -> f32 {
    if millimetres < 0.02 { 0. } else { (0.24 + 0.42 * (1. + millimetres * 1.4).log10() * 1.5).min(1.) }
}

/// How far the eye opens. The light of the evening is a thousand times weaker than that of noon, and still nobody needs
/// a lamp.
fn eye(height: f32) -> f32 {
    const OPEN: [(f32, f32); 7] =
        [(-18., 40.), (-12., 34.), (-6., 8.), (-2., 3.0), (2., 1.25), (10., 0.88), (30., 0.72)];
    let at = OPEN.partition_point(|&(h, _)| h < height);
    match (at.checked_sub(1).map(|before| OPEN[before]), OPEN.get(at)) {
        (Some((from, a)), Some(&(to, b))) => a * (b / a).powf((height - from) / (to - from)),
        (Some((_, last)), None) => last,
        (None, _) => OPEN[0].1,
    }
}

fn smooth(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

/// Where the lightning is now, and how bright. It lights up the clouds once in a while and fades softly, because a sky
/// that flickers hurts some people.
fn lightning(life: f32, thunder: f32) -> (f32, f32) {
    const EVERY: f32 = 7.;
    let which = (life / EVERY).floor();
    let random = |salt: f32| ((which * 12.9898 + salt).sin() * 43_758.547).rem_euclid(1.);
    let since = life - which * EVERY - 1. - random(1.7) * 3.5;
    if thunder < 0.05 || since < 0. {
        return (0.5, 0.);
    }
    let bright = smooth(0., 0.12, since) * (-since * 2.6).exp();
    (0.15 + 0.7 * random(4.1), bright * thunder.min(1.) * (0.6 + 0.4 * random(9.2)))
}

/// How far the sky over a place has turned, in radians.
fn turned(moment: Timestamp, longitude: f64) -> f32 {
    let days = moment.as_millisecond() as f64 / 86_400_000. - 10_957.5;
    (280.460_618_37 + 360.985_647_366_29 * days + longitude).rem_euclid(360.).to_radians() as f32
}
