//! Draws the land around the home as SVG, in any size: the sky of this moment, far hills and a lake.

use std::fmt::Write;

use gpui_kit::{Hsla, Rgba};

use super::{
    climate::{Land, Season},
    plants::{blob, tree},
    sky::{Sky, arc, moon_path, smooth},
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub width: f64,
    pub height: f64,
}

/// The sky from top to horizon, for as long as there is no picture yet.
pub fn air(sky: &Sky) -> [Hsla; 3] {
    let channel = |value: f64| (value / 255.0) as f32;
    Painter::new(sky, &Frame { width: 1.0, height: 1.0 })
        .air
        .map(|Color(r, g, b)| Rgba { r: channel(r), g: channel(g), b: channel(b), a: 1.0 }.into())
}

/// The whole view.
pub fn scene(sky: &Sky, frame: &Frame) -> String {
    Painter::new(sky, frame).scene()
}

#[derive(Clone, Copy)]
pub(super) struct Color(f64, f64, f64);

pub(super) const fn hex(rgb: u32) -> Color {
    Color((rgb >> 16 & 255) as f64, (rgb >> 8 & 255) as f64, (rgb & 255) as f64)
}

impl Color {
    pub(super) fn mix(self, other: Color, t: f64) -> Color {
        let t = t.clamp(0.0, 1.0);
        let blend = |a: f64, b: f64| a + (b - a) * t;
        Color(blend(self.0, other.0), blend(self.1, other.1), blend(self.2, other.2))
    }

    /// The colour as it looks under `light`, where white light changes nothing.
    fn under(self, light: Color) -> Color {
        Color(self.0 * light.0 / 255.0, self.1 * light.1 / 255.0, self.2 * light.2 / 255.0)
    }
}

impl std::fmt::Display for Color {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let byte = |v: f64| v.round().clamp(0.0, 255.0) as u8;
        write!(f, "#{:02x}{:02x}{:02x}", byte(self.0), byte(self.1), byte(self.2))
    }
}

/// Sun altitude, then the sky from top to horizon, then the colour of the light on everything below it.
const SKIES: [(f64, [Color; 3], Color); 7] = [
    (-16.0, [hex(0x060a1c), hex(0x0d1735), hex(0x223463)], hex(0x4c619c)),
    (-9.0, [hex(0x0b1433), hex(0x222d60), hex(0x68538a)], hex(0x5f6cae)),
    (-4.0, [hex(0x1c2b60), hex(0x614f8e), hex(0xe8907c)], hex(0x9384ba)),
    (0.5, [hex(0x3c5595), hex(0xa97ba6), hex(0xffb983)], hex(0xeebcb0)),
    (6.0, [hex(0x5387c6), hex(0xa3c1df), hex(0xffe0b8)], hex(0xfff0dc)),
    (14.0, [hex(0x4489d6), hex(0x86bdec), hex(0xdff0fa)], hex(0xfffaf2)),
    (40.0, [hex(0x2b7bd4), hex(0x6fb3ee), hex(0xcde7f8)], hex(0xffffff)),
];

pub(super) struct Painter {
    pub(super) sky: Sky,
    frame: Frame,
    air: [Color; 3],
    light: Color,
    svg: String,
}

impl Painter {
    fn new(sky: &Sky, frame: &Frame) -> Self {
        let after = SKIES.iter().position(|(altitude, ..)| *altitude > sky.sun_altitude);
        let (from, to) = match after {
            Some(0) => (SKIES[0], SKIES[0]),
            Some(i) => (SKIES[i - 1], SKIES[i]),
            None => (SKIES[SKIES.len() - 1], SKIES[SKIES.len() - 1]),
        };
        let t = if from.0 == to.0 { 0.0 } else { (sky.sun_altitude - from.0) / (to.0 - from.0) };
        let light = from.2.mix(to.2, t);
        // Under clouds the colours go, and at night there is little to lose.
        let overcast = sky.overcast();
        let dull = overcast * (0.8 - 0.35 * sky.darkness());
        // Clouds full of snow are bright.
        let snowing = sky.weather.map_or(0.0, |weather| weather.snow);
        let clouds =
            [0x8a9bb2, 0xa9b7c8, 0xd3dce5].map(|color| hex(color).mix(hex(0xf1f5fb), 0.45 * snowing).under(light));
        let air = std::array::from_fn(|i| from.1[i].mix(to.1[i], t).mix(clouds[i], dull));
        let light = light.mix(light.under(hex(0xd3dbe6).mix(hex(0xf4f7fc), snowing)), overcast);
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">"#,
            w = frame.width,
            h = frame.height
        );
        Self { sky: *sky, frame: *frame, air, light, svg }
    }

    fn scale(&self) -> f64 {
        self.frame.width.min(self.frame.height * 1.55) / 900.0
    }

    /// The far shore of the lake.
    fn shore(&self) -> f64 {
        self.frame.height * 0.66
    }

    pub(super) fn lit(&self, color: u32) -> Color {
        hex(color).under(self.light)
    }

    /// Things far away take on the colour of the sky.
    fn hazy(&self, color: u32, distance: f64) -> Color {
        self.lit(color).mix(self.air[2].mix(self.air[1], 0.35), distance)
    }

    pub(super) fn add(&mut self, piece: std::fmt::Arguments<'_>) {
        self.svg.write_fmt(piece).expect("writing to a string cannot fail");
    }

    fn scene(mut self) -> String {
        self.definitions();
        self.heavens();
        self.landscape();
        self.fog(0.9);
        self.svg.push_str("</svg>");
        self.svg
    }

    fn definitions(&mut self) {
        let [top, middle, low] = self.air;
        let (near, far) = (self.ground_color(0.0), self.ground_color(1.0));
        let lake = low.mix(self.air[0], 0.25);
        let lake_near = self.air[1].mix(self.air[0], 0.55);
        let warm = low.mix(hex(0xfff3d6), 0.55);
        let share = self.shore() / self.frame.height;
        self.add(format_args!(
            r#"<defs>
<linearGradient id="sky" x1="0" y1="0" x2="0" y2="{share:.3}"><stop offset="0" stop-color="{top}"/><stop offset=".55" stop-color="{middle}"/><stop offset="1" stop-color="{low}"/></linearGradient>
<linearGradient id="lake" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{lake}"/><stop offset="1" stop-color="{lake_near}"/></linearGradient>
<linearGradient id="ground" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{far}"/><stop offset="1" stop-color="{near}"/></linearGradient>
<radialGradient id="glow"><stop offset="0" stop-color="{warm}" stop-opacity=".95"/><stop offset=".25" stop-color="{warm}" stop-opacity=".45"/><stop offset="1" stop-color="{warm}" stop-opacity="0"/></radialGradient>
<radialGradient id="moonlight"><stop offset="0" stop-color="{blue}" stop-opacity=".5"/><stop offset=".3" stop-color="{blue}" stop-opacity=".16"/><stop offset="1" stop-color="{blue}" stop-opacity="0"/></radialGradient>
<filter id="soft" x="-50%" y="-50%" width="200%" height="200%"><feGaussianBlur stdDeviation="{blur:.1}"/></filter>
</defs>"#,
            blue = hex(0xdfe9ff),
            blur = 5.0 * self.scale(),
        ));
    }

    fn ground_color(&self, distance: f64) -> Color {
        let climate = self.sky.climate;
        let (near, far) = match (climate.land, climate.season) {
            _ if climate.snow => (0xf6f9ff, 0xc3d2ee),
            (Land::Desert, _) => (0xd9a866, 0xe8c58c),
            (Land::Dry, Season::Summer | Season::Autumn) => (0xc2a55c, 0xd8c07e),
            (Land::Palms, _) => (0x5d9a4a, 0x86bb62),
            (Land::Tundra, _) => (0x8a8f5e, 0xa5a877),
            (_, Season::Winter) => (0x7f8d5a, 0x98a374),
            (_, Season::Spring) => (0x7fae54, 0x9cc574),
            (_, Season::Autumn) => (0x94944c, 0xb0a765),
            (_, Season::Summer) => (0x6f9b4f, 0x8db36a),
        };
        self.lit(near).mix(self.lit(far), distance)
    }

    fn heavens(&mut self) {
        let Frame { width, height } = self.frame;
        let shore = self.shore();
        self.add(format_args!(r#"<rect width="{width}" height="{height}" fill="url(#sky)"/>"#));

        let bright = 1.0 - self.sky.overcast();
        let dark = smooth((self.sky.darkness() - 0.35) / 0.65) * bright;
        if dark > 0.0 {
            let stars = (width * height / 3600.0) as u32;
            for i in 0..stars {
                let (x, y) = (random(i, 1) * width, random(i, 2).powf(1.3) * shore * 0.92);
                let size = 0.45 + random(i, 3).powi(6) * 1.5;
                // Fainter on the left, where the words are.
                let calm = (x / (width * 0.5)).clamp(0.3, 1.0);
                let alpha = calm * dark * (0.3 + 0.7 * random(i, 4)) * (1.0 - (y / shore).powi(3));
                self.add(format_args!(
                    r#"<circle cx="{x:.1}" cy="{y:.1}" r="{size:.2}" fill="{white}" opacity="{alpha:.2}"/>"#,
                    white = hex(0xf4f7ff)
                ));
            }
        }

        let size = 15.0 * self.scale().max(0.8);
        let high = arc(self.sky.progress);
        // On the right, because words go on the left.
        let stage = |share: f64| width * (0.5 + 0.5 * share);
        let share = 0.12 + 0.76 * self.sky.progress;
        let across = stage(if self.sky.leftward { 1.0 - share } else { share });
        if self.sky.sun_altitude > -7.0 {
            let y = shore - (self.sky.sun_altitude / 60.0).min(1.0) * shore * 0.85;
            // Just after sunset the sun is at the end of its path, just before sunrise at the start.
            let x = if self.sky.sun_altitude > 0.0 {
                across
            } else if (self.sky.progress < 0.5) != self.sky.leftward {
                stage(0.88)
            } else {
                stage(0.12)
            };
            let reach = size * (9.0 + 7.0 * self.sky.glow());
            self.add(format_args!(
                r##"<circle cx="{x:.1}" cy="{y:.1}" r="{reach:.1}" fill="url(#glow)" opacity="{through:.2}"/><circle cx="{x:.1}" cy="{y:.1}" r="{size:.1}" fill="#fff6dc" opacity="{bright:.2}"/>"##,
                through = 0.25 + 0.75 * bright,
            ));
        }
        if self.sky.sun_altitude < -5.0 {
            let y = shore * (0.62 - 0.42 * high);
            let brightness = 1.0 - (self.sky.moon_phase * std::f64::consts::TAU).cos().max(-1.0) * 0.5 - 0.5;
            let r = size * 1.15;
            let whole = self.air[0].mix(hex(0xb9c8ee), 0.16);
            let (tilt, lit) = (self.sky.moon_tilt, moon_path(self.sky.moon_phase, r));
            self.add(format_args!(
                r##"<g transform="translate({across:.1} {y:.1}) rotate({tilt:.0})"><circle r="{halo:.1}" fill="url(#moonlight)" opacity="{glow:.2}"/><g opacity="{bright:.2}"><circle r="{r:.1}" fill="{whole}"/><path d="{lit}" fill="#f5f3e6"/></g></g>"##,
                halo = r * 7.0,
                glow = 0.25 + 0.75 * brightness,
            ));
        }

        match self.sky.weather {
            Some(weather) => self.clouds(weather.clouds),
            None => self.wisps(),
        }
    }

    /// Clouds the way they are drawn in a picture book: round on top, and melting away below.
    fn clouds(&mut self, share: f64) {
        let Frame { width, .. } = self.frame;
        let (shore, scale) = (self.shore(), self.scale());
        let high = self.air[1].mix(self.lit(0xffffff), 0.62 - 0.3 * self.sky.overcast());
        let low = self.air[1].mix(self.air[2], 0.6);
        self.add(format_args!(
            r#"<defs><linearGradient id="cloud" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{high}"/><stop offset=".45" stop-color="{high}" stop-opacity=".75"/><stop offset="1" stop-color="{low}" stop-opacity="0"/></linearGradient></defs>"#
        ));
        // The first ones are far away: small, low and pale.
        let count = (share * 15.0).round() as u32;
        for i in 0..count {
            let near = f64::from(i) / 14.0;
            let long = (150.0 + 210.0 * near) * (0.8 + 0.5 * random(i, 61)) * scale;
            // Spread evenly, with a little disorder.
            let x = (f64::from(i) * 0.382 + 0.55 + 0.08 * random(i, 62)).fract() * (width + long) - long * 0.5;
            let y = shore * (0.66 - 0.56 * near + 0.1 * random(i, 63));
            let puffs = 5 + i % 3;
            let shape: String = (0..puffs)
                .map(|puff| {
                    let along = (f64::from(puff) + 0.5) / f64::from(puffs) - 0.5;
                    let middle = 1.0 - (along * 2.0).powi(2);
                    let r = long * (0.07 + 0.1 * middle + 0.035 * random(i * 8 + puff, 64));
                    blob(x + along * long, y - r * 0.55, r * 1.25, r)
                })
                .collect();
            let opacity = 0.5 + 0.35 * near;
            self.add(format_args!(r#"<path d="{shape}" fill="url(#cloud)" opacity="{opacity:.2}"/>"#));
        }
    }

    /// Thin bands of cloud that catch the light of a low sun.
    fn wisps(&mut self) {
        let Frame { width, .. } = self.frame;
        let shore = self.shore();
        let cloud = self.air[2].mix(hex(0xffffff), 0.35 * (1.0 - self.sky.darkness()));
        for i in 0..5 {
            let x = random(i, 11) * width;
            let y = shore * (0.42 + 0.42 * random(i, 12));
            let length = width.min(900.0) * (0.16 + 0.2 * random(i, 13));
            let opacity = (0.16 + 0.34 * self.sky.glow()) * (0.5 + 0.5 * random(i, 14));
            self.add(format_args!(
                r#"<g fill="{cloud}" opacity="{opacity:.2}" filter="url(#soft)"><ellipse cx="{x:.0}" cy="{y:.0}" rx="{length:.0}" ry="{thin:.1}"/><ellipse cx="{x2:.0}" cy="{y2:.0}" rx="{short:.0}" ry="{thin:.1}"/></g>"#,
                thin = 3.2 * self.scale(),
                x2 = x + length * 0.4,
                y2 = y - 7.0 * self.scale(),
                short = length * 0.5,
            ));
        }
    }

    /// Hides what is far away, and lies on the ground.
    fn fog(&mut self, thick: f64) {
        if !self.sky.weather.is_some_and(|weather| weather.fog) {
            return;
        }
        let Frame { width, height } = self.frame;
        let color = self.air[2].mix(self.air[1], 0.3);
        let (id, top) = ((thick * 10.0) as u32, self.shore() - 190.0 * self.scale());
        self.add(format_args!(
            r#"<defs><linearGradient id="fog{id}" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{color}" stop-opacity="0"/><stop offset=".4" stop-color="{color}" stop-opacity="{thick}"/><stop offset=".62" stop-color="{color}" stop-opacity="{less:.2}"/><stop offset="1" stop-color="{color}" stop-opacity="0"/></linearGradient></defs><rect x="0" y="{top:.1}" width="{width}" height="{deep:.1}" fill="url(#fog{id})"/>"#,
            less = thick * 0.6,
            deep = height - top,
        ));
    }

    fn landscape(&mut self) {
        let Frame { width, .. } = self.frame;
        let (shore, scale) = (self.shore(), self.scale());
        let climate = self.sky.climate;
        let snow = climate.snow;

        let (far, middle, near) = match (climate.land, climate.season) {
            _ if snow => (0xb9c9e8, 0x8ea6cf, 0x4a6288),
            (Land::Desert, _) => (0xc99a80, 0xd6a374, 0x8d8a55),
            (Land::Dry, Season::Summer | Season::Autumn) => (0xa9a0b0, 0xb79f72, 0x7f8451),
            (Land::Palms, _) => (0x86acb8, 0x4f9a78, 0x2f7a50),
            (Land::Leafy, Season::Autumn) => (0x9aa2bd, 0x9a8a5e, 0xa8713c),
            (Land::Leafy, Season::Winter) => (0x9aa7bf, 0x7d8a78, 0x6f6a5c),
            (Land::Leafy, Season::Spring) => (0x93aac6, 0x7aa673, 0x74a055),
            _ => (0x8fa7c4, 0x5f8a78, 0x3d6b4c),
        };
        let (far, middle, near) = (self.hazy(far, 0.62), self.hazy(middle, 0.4), self.hazy(near, 0.2));
        let steep = matches!(climate.land, Land::Firs | Land::Tundra);
        let peaks = ridge(width, shore, if steep { 150.0 } else { 104.0 } * scale, 46.0 * scale, 3, steep);
        self.add(format_args!(r#"<path d="{peaks}" fill="{far}"/>"#));
        if snow {
            let caps = far.mix(self.lit(0xffffff), 0.35);
            let lower = ridge(width, shore, 120.0 * scale, 40.0 * scale, 5, true);
            self.add(format_args!(r#"<path d="{lower}" fill="{caps}" opacity=".5"/>"#));
        }
        let hills = ridge(width, shore, 74.0 * scale, 26.0 * scale, 8, false);
        self.add(format_args!(r#"<path d="{hills}" fill="{middle}"/>"#));

        // What grows on the far shore.
        let mut forest = String::new();
        let mut x = -10.0;
        let mut i = 0;
        let (height_there, gap) = match climate.land {
            Land::Firs => (1.0, 1.0),
            Land::Leafy | Land::Palms => (0.8, 1.3),
            Land::Dry => (0.55, 2.6),
            Land::Desert => (0.2, 5.0),
            Land::Tundra => (0.16, 2.0),
        };
        while x < width + 10.0 {
            let tall = (16.0 + 26.0 * random(i, 21) + 14.0 * (x / (90.0 * scale) + 1.0).sin().max(0.0)) * scale;
            let tall = tall * height_there;
            forest += &match climate.land {
                Land::Firs => tree(x, shore + 2.0, tall, 0.36),
                Land::Dry if i % 3 == 0 => blob(x, shore - tall * 0.8, tall * 0.26, tall * 0.95),
                _ => blob(x, shore - tall * 0.42, tall * 0.5, tall * 0.48),
            };
            x += (5.0 + 7.0 * random(i, 22)) * scale * gap;
            i += 1;
        }
        self.add(format_args!(r#"<path d="{forest}" fill="{near}"/>"#));

        self.plain(near);
    }

    /// In front of the far shore: a lake, or sand where there is no water.
    fn plain(&mut self, near: Color) {
        let Frame { width, height } = self.frame;
        let (shore, scale) = (self.shore(), self.scale());
        let deep = height - shore;
        if self.sky.climate.land == Land::Desert {
            let (light, dark) = (self.hazy(0xf0cf98, 0.25), self.hazy(0xc8925a, 0.2));
            self.add(format_args!(r#"<rect x="0" y="{shore:.1}" width="{width}" height="{deep:.1}" fill="{light}"/>"#));
            for (i, y) in [14.0, 34.0, 58.0].into_iter().enumerate() {
                let i = i as u32;
                let dunes = ridge(width, shore + (y + 30.0) * scale, 30.0 * scale, 9.0 * scale, 40 + i, false);
                let color = light.mix(dark, 0.3 + 0.25 * f64::from(i));
                self.add(format_args!(r#"<path d="{dunes}" fill="{color}"/>"#));
            }
            return;
        }
        self.add(format_args!(
            r#"<rect x="0" y="{shore:.1}" width="{width}" height="{deep:.1}" fill="url(#lake)"/><rect x="0" y="{shore:.1}" width="{width}" height="{dim:.1}" fill="{near}" opacity=".45" filter="url(#soft)"/>"#,
            dim = 14.0 * scale,
        ));
        let glint = self.air[2].mix(hex(0xffffff), 0.5);
        for i in 0..26 {
            let x = random(i, 31) * width;
            let y = shore + (16.0 + 60.0 * random(i, 32)) * scale;
            let length = (12.0 + 46.0 * random(i, 33)) * scale;
            self.add(format_args!(
                r#"<rect x="{x:.0}" y="{y:.1}" width="{length:.0}" height="{thick:.1}" rx=".8" fill="{glint}" opacity="{alpha:.2}"/>"#,
                thick = 1.3 * scale,
                alpha = 0.1 + 0.25 * random(i, 34),
            ));
        }
    }
}

/// A line of hills from the left edge to the right, `high` above the shore on average.
fn ridge(width: f64, shore: f64, high: f64, vary: f64, seed: u32, jagged: bool) -> String {
    let phase = |i| random(seed, i) * std::f64::consts::TAU;
    let long = vary * 6.5;
    let mut path = format!("M0 {:.1} ", shore + 2.0);
    let step = if jagged { vary * 0.28 } else { vary * 0.7 };
    let mut x = 0.0;
    let mut i = 0;
    while x < width + step {
        let mut y = (x / long + phase(1)).sin() * 0.6 + (x / long * 2.3 + phase(2)).sin() * 0.4;
        if jagged {
            y += ((x / long * 5.1 + phase(3)).sin().abs() - 0.5) * 0.55 + (random(i, seed) - 0.5) * 0.2;
        }
        let _ = write!(path, "L{x:.1} {:.1} ", shore - high * 0.62 - vary * y);
        x += step;
        i += 1;
    }
    let _ = write!(path, "L{width} {:.1}Z", shore + 2.0);
    path
}

/// The same number between 0 and 1 for the same input, so the stars stay where they are.
pub(super) fn random(index: u32, salt: u32) -> f64 {
    let mut n = u64::from(index) << 32 | u64::from(salt);
    n = n.wrapping_add(0x9e37_79b9_7f4a_7c15);
    n = (n ^ (n >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    n = (n ^ (n >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (n ^ (n >> 31)) as f64 / u64::MAX as f64
}
