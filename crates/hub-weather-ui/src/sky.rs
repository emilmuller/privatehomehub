//! Paints the sky as SVG: its light at this height of the sun, clouds, rain, snow, stars and the moon. There is no land
//! under it, because nobody knows what it looks like there.

use std::{f64::consts::TAU, fmt::Write};

use gpui_kit::{Hsla, Rgba};
use hub_client::protocol::Weather;
use hub_ui::Sky;

#[derive(Clone, Copy)]
struct Color(f64, f64, f64);

const fn hex(rgb: u32) -> Color {
    Color((rgb >> 16 & 255) as f64, (rgb >> 8 & 255) as f64, (rgb & 255) as f64)
}

impl Color {
    fn mix(self, other: Self, t: f64) -> Self {
        let blend = |a: f64, b: f64| a + (b - a) * t.clamp(0., 1.);
        Self(blend(self.0, other.0), blend(self.1, other.1), blend(self.2, other.2))
    }
}

impl std::fmt::Display for Color {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let byte = |value: f64| value.round().clamp(0., 255.) as u8;
        write!(f, "#{:02x}{:02x}{:02x}", byte(self.0), byte(self.1), byte(self.2))
    }
}

/// The height of the sun, then the sky from top to bottom, then the side of the clouds that catches the light.
const SKIES: [(f64, [Color; 3], Color); 7] = [
    (-16., [hex(0x050918), hex(0x0c1531), hex(0x1b2a55)], hex(0x33426e)),
    (-9., [hex(0x0b1433), hex(0x222d60), hex(0x5a4a80)], hex(0x4c5388)),
    (-4., [hex(0x1c2b60), hex(0x614f8e), hex(0xe8907c)], hex(0xa783a4)),
    (0.5, [hex(0x3c5595), hex(0xa97ba6), hex(0xffb983)], hex(0xffcdb0)),
    (6., [hex(0x4a7fc0), hex(0x96b8da), hex(0xffe0b8)], hex(0xfff0dc)),
    (14., [hex(0x3a80d0), hex(0x79b3e6), hex(0xcfe6f5)], hex(0xffffff)),
    (40., [hex(0x2470cc), hex(0x5fa8ea), hex(0xb9dcf5)], hex(0xffffff)),
];

struct Light {
    air: [Color; 3],
    /// The lit and the dark side of a cloud.
    cloud: (Color, Color),
}

fn light(sky: &Sky, weather: Weather) -> Light {
    let after = SKIES.iter().position(|(height, ..)| *height > sky.sun_altitude).unwrap_or(SKIES.len() - 1);
    let (from, to) = (SKIES[after.saturating_sub(1)], SKIES[after]);
    let t = if from.0 == to.0 { 0. } else { (sky.sun_altitude - from.0) / (to.0 - from.0) };
    let lit = from.2.mix(to.2, t);
    // A covered sky is grey, darker when it rains, and bright when it is full of snow.
    let grey = hex(0x5d6b7d).mix(hex(0x47525f), weather.rain).mix(hex(0x8f9cae), weather.snow);
    let night = night(sky);
    let grey = grey.mix(hex(0x141b2e), night * 0.85);
    let covered = overcast(weather);
    // Thick clouds take the warmth out of the light.
    let pale = hex(0xe3ebf4);
    let air = std::array::from_fn(|at| {
        let clear = from.1[at].mix(to.1[at], t);
        clear.mix(grey.mix(pale, 0.13 * at as f64 * (1. - 0.6 * night)), covered * 0.9)
    });
    Light { air, cloud: (lit.mix(grey.mix(pale, 0.3 * (1. - night)), 0.08 + 0.85 * covered), grey.mix(air[1], 0.4)) }
}

/// 0 while the clouds let the sky show, 1 when they are everywhere.
fn overcast(weather: Weather) -> f64 {
    ((weather.clouds - 0.45) / 0.5).clamp(0., 1.).max(if weather.fog { 0.8 } else { 0. })
}

/// 0 by day, 1 when it is as dark as it gets.
fn night(sky: &Sky) -> f64 {
    ((-sky.sun_altitude - 1.) / 11.).clamp(0., 1.)
}

/// From top to bottom, for as long as there is no picture yet.
pub fn air(sky: &Sky, weather: Weather) -> [Hsla; 3] {
    let channel = |value: f64| (value / 255.) as f32;
    light(sky, weather).air.map(|Color(r, g, b)| Rgba { r: channel(r), g: channel(g), b: channel(b), a: 1. }.into())
}

/// Always the same for the same numbers, so that the clouds stay where they are when it is painted again.
fn random(index: u32, salt: u32) -> f64 {
    let mut n = u64::from(index) << 32 | u64::from(salt);
    n = n.wrapping_add(0x9e37_79b9_7f4a_7c15);
    n = (n ^ (n >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    n = (n ^ (n >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (n ^ (n >> 31)) as f64 / u64::MAX as f64
}

/// `day` is how much of the day is over by the sun, which stands highest in the middle of it.
pub fn paint(sky: &Sky, day: f64, weather: Weather, width: f64, height: f64) -> String {
    let mut svg = String::new();
    draw(&mut svg, sky, day, weather, width, height).expect("writing to a string cannot fail");
    svg
}

fn draw(svg: &mut String, sky: &Sky, day: f64, weather: Weather, width: f64, height: f64) -> std::fmt::Result {
    let Light { air: [top, middle, low], cloud: (lit, dark) } = light(sky, weather);
    let (covered, night) = (overcast(weather), night(sky));
    let warm = low.mix(hex(0xfff3d6), 0.6);
    write!(
        svg,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}"><defs>
<linearGradient id="air" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{top}"/><stop offset=".55" stop-color="{middle}"/><stop offset="1" stop-color="{low}"/></linearGradient>
<radialGradient id="sun"><stop offset="0" stop-color="{warm}" stop-opacity=".95"/><stop offset=".2" stop-color="{warm}" stop-opacity=".45"/><stop offset="1" stop-color="{warm}" stop-opacity="0"/></radialGradient>
<radialGradient id="moon"><stop offset="0" stop-color="#dfe9ff" stop-opacity=".4"/><stop offset=".3" stop-color="#dfe9ff" stop-opacity=".12"/><stop offset="1" stop-color="#dfe9ff" stop-opacity="0"/></radialGradient>
<filter id="far" x="-30%" y="-60%" width="160%" height="220%"><feGaussianBlur stdDeviation="{far:.1}"/></filter>
</defs><rect width="{width}" height="{height}" fill="url(#air)"/>"##,
        far = height * 0.075,
    )?;

    let open = 1. - covered;
    if night > 0.3 && open > 0. {
        for star in 0..(width * height / 2200.) as u32 {
            let (x, y) = (random(star, 1) * width, random(star, 2).powf(1.3) * height * 0.9);
            let size = 0.4 + random(star, 3).powi(6) * 1.3;
            let bright = open * (night - 0.3) / 0.7 * (0.3 + 0.7 * random(star, 4));
            write!(svg, r##"<circle cx="{x:.1}" cy="{y:.1}" r="{size:.2}" fill="#f4f7ff" opacity="{bright:.2}"/>"##)?;
        }
    }

    // Words go on the left, so everything that shines goes over the right half: the sun from east to west during the day.
    let across = |share: f64| {
        let share = share.clamp(0., 1.);
        width * (0.52 + 0.42 * if sky.leftward { 1. - share } else { share })
    };
    let size = height * 0.075;
    if sky.sun_altitude > -6. {
        let (x, y) = (across(day), height * (0.86 - (sky.sun_altitude / 55.).min(1.) * 0.62));
        let (halo, through) = (size * 9., 0.2 + 0.8 * open);
        write!(svg, r#"<circle cx="{x:.1}" cy="{y:.1}" r="{halo:.1}" fill="url(#sun)" opacity="{through:.2}"/>"#)?;
        write!(svg, r##"<circle cx="{x:.1}" cy="{y:.1}" r="{size:.1}" fill="#fffaea" opacity="{open:.2}"/>"##)?;
    } else {
        let (x, y) = (across(0.62), height * 0.34);
        let shines = (1. - (sky.moon_phase * TAU).cos()) / 2.;
        let halo = size * 6.;
        // The right side is lit while it grows, seen from the north.
        let turned = if (sky.moon_phase < 0.5) == sky.leftward { -1 } else { 1 };
        let (edge, bulges) = ((sky.moon_phase * TAU).cos().abs() * size, u8::from(shines > 0.5));
        write!(
            svg,
            r##"<g transform="translate({x:.1} {y:.1})"><circle r="{halo:.1}" fill="url(#moon)" opacity="{shine:.2}"/><g opacity="{open:.2}" transform="scale({turned} 1)"><circle r="{size:.1}" fill="#b9c8ee" opacity=".1"/><path d="M0,{up:.1} A{size:.1},{size:.1} 0 0 1 0,{size:.1} A{edge:.1},{size:.1} 0 0 {bulges} 0,{up:.1}Z" fill="#f5f3e6"/></g></g>"##,
            shine = shines * (0.3 + 0.7 * open),
            up = -size,
        )?;
    }

    // Clouds are what noise looks like where there is enough of it: more of it with more clouds, and dark where they are
    // thick. The same noise twice, so that the shade lies in the clouds.
    if weather.clouds > 0.04 {
        let least = 0.66 - 0.42 * weather.clouds;
        let (wide, tall) = (1.15 / height, 2.6 / height);
        let bodies = [("lit", lit, 5.5, least, 0.92), ("shade", dark, 3.6, least + 0.1 - 0.03 * covered, 0.8)];
        for (id, Color(r, g, b), steep, least, opacity) in bodies {
            write!(
                svg,
                r##"<filter id="{id}" x="0" y="0" width="100%" height="100%" color-interpolation-filters="sRGB"><feTurbulence type="fractalNoise" baseFrequency="{wide:.5} {tall:.5}" numOctaves="5" seed="7"/><feColorMatrix values="0 0 0 0 {r:.3} 0 0 0 0 {g:.3} 0 0 0 0 {b:.3} {steep} 0 0 0 {less:.3}"/></filter><rect width="{width}" height="{height}" filter="url(#{id})" opacity="{opacity}"/>"##,
                r = r / 255.,
                g = g / 255.,
                b = b / 255.,
                less = -steep * least,
            )?;
        }
    }

    let fall = width * height / 1000.;
    for drop in 0..(fall * weather.rain * 1.3) as u32 {
        let (x, y) = (random(drop, 71) * width * 1.1, random(drop, 72) * height * 1.1);
        let (near, slant) = (random(drop, 73), 0.22);
        let long = height * (0.045 + 0.075 * near);
        write!(
            svg,
            r##"<path d="M{x:.1},{y:.1} l{left:.1},{long:.1}" stroke="#e6f0ff" stroke-width="{wide:.2}" stroke-linecap="round" opacity="{clear:.2}"/>"##,
            left = -long * slant,
            wide = 0.6 + 0.7 * near,
            clear = 0.1 + 0.26 * near,
        )?;
    }
    for flake in 0..(fall * weather.snow * 1.1) as u32 {
        let (x, y) = (random(flake, 81) * width, random(flake, 82) * height);
        let near = random(flake, 83).powi(3);
        let (size, clear) = (0.8 + 2.4 * near, 0.35 + 0.5 * random(flake, 84));
        write!(svg, r##"<circle cx="{x:.1}" cy="{y:.1}" r="{size:.2}" fill="#fff" opacity="{clear:.2}"/>"##)?;
    }
    if weather.fog {
        for band in 0..5 {
            let (x, y) = (random(band, 91) * width, height * (0.3 + 0.16 * f64::from(band)));
            let (wide, tall) = (width * 0.6, height * 0.11);
            write!(
                svg,
                r##"<ellipse cx="{x:.1}" cy="{y:.1}" rx="{wide:.1}" ry="{tall:.1}" fill="{lit}" opacity=".3" filter="url(#far)"/>"##
            )?;
        }
    }
    svg.push_str("</svg>");
    Ok(())
}
