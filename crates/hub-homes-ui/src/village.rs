//! Draws the homes of friends as a small village at night, with your own in the middle. There is light in the windows
//! of every home whose hub is there, and a string of lamps leads to it.
//!
//! It is the same in light and dark mode: homes that are far apart meet where everybody has a night. There are no
//! seasons in it, because those differ too.

use std::{f32::consts::TAU, fmt::Write};

/// How high the whole picture is.
pub const HEIGHT: f32 = 288.;
/// Where homes stand, seen from the middle, the closest first, and how large they are.
pub const SPOTS: [(f32, f32); 6] =
    [(172., 0.94), (-172., 0.94), (312., 0.84), (-312., 0.84), (444., 0.76), (-444., 0.76)];
/// What a home needs to both sides of its middle, for its name.
pub const HALF: f32 = 62.;

/// The moon as it is above your home.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moon {
    /// From new (0) to full (0.5) and on to new.
    pub phase: f32,
    /// Seen from the south it is lit on the other side.
    pub is_turned: bool,
}

/// A home in the village.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct House {
    /// Decides how it looks, so that everybody recognises it again.
    pub seed: u32,
    pub light: Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Light {
    /// Its hub is there.
    On,
    Off,
    /// Dark, and nothing leads there any more.
    Ended,
    /// Only the outline of a home that could be there.
    Dreamt,
}

/// Where your own home stands. In a narrow window it moves to the left, so that there is always room for a friend's.
pub fn middle(width: f32) -> f32 {
    let closest = SPOTS[0].0;
    if width / 2. < closest + HALF { (width - closest) / 2. } else { width / 2. }
}

/// How many homes there is room for beside your own.
pub fn room(width: f32) -> usize {
    let fits = |x: f32| middle(width) + x >= HALF && middle(width) + x + HALF <= width;
    SPOTS.iter().take_while(|(x, _)| fits(*x)).count().max(1)
}

/// The height of the ground in the picture, `x` from the middle.
pub fn ground(x: f32) -> f32 {
    HEIGHT * 0.685 + x * x * 0.00005 + (x * 0.021).sin() * 1.5
}

pub fn paint(houses: &[House], moon: Moon, width: f32, height: f32) -> String {
    let mut svg = String::new();
    draw(&mut svg, houses, moon, width, height).expect("writing to a string cannot fail");
    svg
}

/// Always the same for the same thing, from 0 to 1.
fn random(thing: u32, about: u32) -> f32 {
    let mut n = thing.wrapping_mul(0x9e37_79b9) ^ about.wrapping_mul(0x85eb_ca6b);
    n = (n ^ (n >> 15)).wrapping_mul(0x2c1b_3c6d);
    n = (n ^ (n >> 12)).wrapping_mul(0x297a_2d39);
    (n ^ (n >> 15)) as f32 / u32::MAX as f32
}

fn draw(svg: &mut String, houses: &[House], moon: Moon, width: f32, height: f32) -> std::fmt::Result {
    let middle = middle(width);
    write!(
        svg,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}"><defs>
<linearGradient id="air" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#0c1336"/><stop offset=".38" stop-color="#25306f"/><stop offset=".68" stop-color="#6d67b4"/><stop offset=".8" stop-color="#b48fc4"/></linearGradient>
<linearGradient id="far" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#5a5ca6"/><stop offset="1" stop-color="#4a4c94"/></linearGradient>
<linearGradient id="near" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#36407f"/><stop offset="1" stop-color="#2a3370"/></linearGradient>
<linearGradient id="ground" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#1c2657"/><stop offset=".5" stop-color="#121a41"/><stop offset="1" stop-color="#0d1434"/></linearGradient>
<linearGradient id="pane" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#ffe9b4"/><stop offset="1" stop-color="#ffc163"/></linearGradient>
<radialGradient id="warm"><stop offset="0" stop-color="#ffc76b" stop-opacity=".6"/><stop offset=".35" stop-color="#ffb65c" stop-opacity=".22"/><stop offset="1" stop-color="#ffb65c" stop-opacity="0"/></radialGradient>
<radialGradient id="moon"><stop offset="0" stop-color="#dfe9ff" stop-opacity=".4"/><stop offset=".3" stop-color="#dfe9ff" stop-opacity=".12"/><stop offset="1" stop-color="#dfe9ff" stop-opacity="0"/></radialGradient>
<linearGradient id="smoke" x1="0" y1="1" x2="0" y2="0"><stop offset="0" stop-color="#e9e4f7" stop-opacity=".34"/><stop offset="1" stop-color="#e9e4f7" stop-opacity="0"/></linearGradient>
</defs><rect width="{width}" height="{height}" fill="url(#air)"/>"##,
    )?;
    for star in 0..(width * height / 1900.) as u32 {
        let (x, y) = (random(star, 1) * width, random(star, 2).powf(1.4) * height * 0.6);
        let (size, bright) =
            (0.4 + random(star, 3).powi(6) * 1.2, (1. - y / (height * 0.66)) * (0.3 + 0.7 * random(star, 4)));
        write!(svg, r##"<circle cx="{x:.1}" cy="{y:.1}" r="{size:.2}" fill="#f4f7ff" opacity="{bright:.2}"/>"##)?;
    }
    let (x, y) = (width / 2. + (width * 0.36).min(430.), height * 0.2);
    let shines = (1. - (moon.phase * TAU).cos()) / 2.;
    // The right side is lit while it grows, seen from the north.
    let side = if (moon.phase < 0.5) == moon.is_turned { -1 } else { 1 };
    let (edge, bulges) = ((moon.phase * TAU).cos().abs() * 13., u8::from(shines > 0.5));
    write!(
        svg,
        r##"<g transform="translate({x:.1} {y:.1})"><circle r="80" fill="url(#moon)" opacity="{:.2}"/><g transform="scale({side} 1)"><circle r="13" fill="#b9c8ee" opacity=".12"/><path d="M0,-13 A13,13 0 0 1 0,13 A{edge:.1},13 0 0 {bulges} 0,-13Z" fill="#f7f3e3"/></g></g>"##,
        0.25 + 0.75 * shines,
    )?;
    ridge(svg, width, height, "far", 0.56, 0.075, 0.0105, 0.7)?;
    ridge(svg, width, height, "near", 0.635, 0.045, 0.0137, 2.4)?;
    for tree in 0..(width / 13.) as u32 {
        let x = (tree as f32 + random(tree, 11)) * 13.;
        let y = height * (0.635 + 0.045 * ridge_at(x - middle, 0.0137, 2.4)) + 2.;
        plant(svg, x, y, 0.42 + 0.34 * random(tree, 12), random(tree, 13), "#2b346f")?;
    }

    write!(svg, r#"<path d="M0,{height}"#)?;
    for step in 0..=(width / 12.).ceil() as u32 {
        let x = step as f32 * 12.;
        write!(svg, " L{x:.1},{:.1}", ground(x - middle))?;
    }
    write!(svg, r#" L{:.1},{height}Z" fill="url(#ground)"/>"#, width + 12.)?;

    let places = SPOTS.iter().take(room(width)).zip(houses);
    // Between the homes, where nobody stands.
    let free = |x: f32| x.abs() > 78. && places.clone().all(|((at, size), _)| (x - at).abs() > 48. * size);
    for tree in 0..(width / 21.) as u32 {
        let x = (tree as f32 + random(tree, 21)) * 21. - middle;
        if free(x) {
            plant(svg, x + middle, ground(x) + 3., 0.7 + 0.55 * random(tree, 22), random(tree, 23), "#172049")?;
        }
    }
    // From one home to the next, beginning in the middle, so that the farther ones hang on the closer ones.
    for side in [1., -1.] {
        let mut from = if side > 0. { (55., ground(0.) - 67.) } else { (-24., ground(0.) - 73.) };
        for ((x, size), house) in places.clone().filter(|((x, _), _)| x * side > 0.) {
            let (out, high) = ridge_of(house.seed);
            let end = |out: f32| (x + out * size * side, ground(*x) - high * size);
            let to = end(-out);
            if matches!(house.light, Light::On | Light::Off) {
                lamps(svg, middle, from, to, house.light == Light::On)?;
            }
            from = end(out);
        }
    }
    for ((x, size), house) in places {
        building(svg, x + middle, ground(*x) + 2., *size, house)?;
    }
    own(svg, middle, ground(0.) + 2.)?;
    svg.write_str("</svg>")
}

fn ridge_at(x: f32, wave: f32, shift: f32) -> f32 {
    ((x * wave + shift).sin() + 0.45 * (x * wave * 2.3 + shift * 3.).sin()) / 1.45
}

#[expect(clippy::too_many_arguments, reason = "they are the shape of the hills")]
fn ridge(
    svg: &mut String,
    width: f32,
    height: f32,
    paint: &str,
    at: f32,
    rises: f32,
    wave: f32,
    shift: f32,
) -> std::fmt::Result {
    write!(svg, r#"<path d="M0,{height}"#)?;
    for step in 0..=(width / 10.).ceil() as u32 {
        let x = step as f32 * 10.;
        write!(svg, " L{x:.1},{:.1}", height * (at + rises * ridge_at(x - width / 2., wave, shift)))?;
    }
    write!(svg, r#" L{:.1},{height}Z" fill="url(#{paint})"/>"#, width + 10.)
}

/// A tree, of the kinds that grow nearly everywhere: some are round and some are pointed.
fn plant(svg: &mut String, x: f32, y: f32, size: f32, kind: f32, color: &str) -> std::fmt::Result {
    write!(
        svg,
        r#"<g transform="translate({x:.1} {y:.1}) scale({size:.2})" fill="{color}"><rect x="-1.2" y="-9" width="2.4" height="9"/>"#
    )?;
    svg.write_str(match kind {
        ..0.4 => r#"<path d="M0,-34 C5,-24 8,-14 7.500,-7 Q0,-4 -7.500,-7 C-8,-14 -5,-24 0,-34Z"/>"#,
        ..0.75 => r#"<path d="M-11,-15 a8,8 0 0 1 5,-10 a8,8 0 0 1 13,0 a8,8 0 0 1 4,11 a7,7 0 0 1 -9,5 a8,8 0 0 1 -13,-6Z"/>"#,
        _ => r#"<path d="M-8,-6 a8,7 0 0 1 16,0Z"/>"#,
    })?;
    svg.write_str("</g>")
}

/// A string with lamps on it, that hangs from one roof to the next.
fn lamps(svg: &mut String, middle: f32, from: (f32, f32), to: (f32, f32), lit: bool) -> std::fmt::Result {
    let long = (to.0 - from.0).abs();
    let low = ((from.0 + to.0) / 2., from.1.max(to.1) + long * 0.2);
    let at = |t: f32| {
        let mix = |a: f32, b: f32, c: f32| (1. - t) * (1. - t) * a + 2. * t * (1. - t) * b + t * t * c;
        (middle + mix(from.0, low.0, to.0), mix(from.1, low.1, to.1))
    };
    let ((x1, y1), (x2, y2)) = (at(0.), at(1.));
    write!(
        svg,
        r##"<path d="M{x1:.1},{y1:.1} Q{:.1},{:.1} {x2:.1},{y2:.1}" fill="none" stroke="#0f173c" stroke-width="1.1" opacity=".85"/>"##,
        middle + low.0,
        low.1,
    )?;
    let count = (long / 13.) as u32;
    for lamp in 1..count {
        let (x, y) = at(lamp as f32 / count as f32);
        let y = y + 2.4;
        if lit {
            write!(
                svg,
                r##"<circle cx="{x:.1}" cy="{y:.1}" r="10" fill="url(#warm)"/><circle cx="{x:.1}" cy="{y:.1}" r="1.9" fill="#ffe7ad"/>"##
            )?;
        } else {
            write!(svg, r##"<circle cx="{x:.1}" cy="{y:.1}" r="1.700" fill="#4b5490"/>"##)?;
        }
    }
    Ok(())
}

/// Walls and roofs, as they look at night.
const COLORS: [(&str, &str); 6] = [
    ("#8d4a5c", "#2d2450"),
    ("#a99bb4", "#4a3357"),
    ("#4f7d8a", "#22305e"),
    ("#6f72b6", "#2a2a62"),
    ("#b0835f", "#43305a"),
    ("#6d8f86", "#2a3a5e"),
];

fn kind(seed: u32) -> u32 {
    seed / COLORS.len() as u32 % 3
}

/// How far the ridge of its roof reaches to each side, and how high it is.
fn ridge_of(seed: u32) -> (f32, f32) {
    [(0., 64.), (31., 56.), (0., 79.)][kind(seed) as usize]
}

fn building(svg: &mut String, x: f32, y: f32, size: f32, house: &House) -> std::fmt::Result {
    write!(svg, r#"<g transform="translate({x:.1} {y:.1}) scale({size:.2})">"#)?;
    let (walls, roof) = COLORS[house.seed as usize % COLORS.len()];
    let mut home = Home { svg, light: house.light };
    match (house.light, kind(house.seed)) {
        (Light::Dreamt, _) => home.svg.write_str(
            r##"<path d="M-29,0 V-38 H29 V0 M-36,-34 L0,-64 L36,-34 M-7,0 V-18 H7 V0" fill="none" stroke="#c9cdf5" stroke-width="1.6" stroke-dasharray="4 4.500" stroke-linecap="round" stroke-linejoin="round" opacity=".5"/>"##,
        )?,
        (_, 0) => {
            home.shine(0., -20., 62.)?;
            home.chimney(16., -64.)?;
            home.gable(0., 58., 36., 28., walls, roof)?;
            home.window(-20., -30., 12., 14.)?;
            home.window(8., -30., 12., 14.)?;
            home.window(-4., -50., 8., 9.)?;
            home.door(-6., 11.)?;
        }
        (_, 1) => {
            home.shine(0., -16., 70.)?;
            home.chimney(22., -61.)?;
            home.long(0., 80., 30., 26., walls, roof)?;
            home.window(-33., -23., 12., 11.)?;
            home.window(-16., -23., 12., 11.)?;
            home.window(21., -23., 12., 11.)?;
            home.door(5., 10.)?;
        }
        (_, _) => {
            home.shine(0., -28., 66.)?;
            home.chimney(-15., -72.)?;
            home.gable(0., 48., 54., 25., walls, roof)?;
            home.window(-17., -48., 11., 13.)?;
            home.window(6., -48., 11., 13.)?;
            home.window(6., -26., 11., 13.)?;
            home.door(-16., 11.)?;
        }
    }
    svg.write_str("</g>")
}

/// The home of whoever looks at it. The largest one, and there is always somebody in.
fn own(svg: &mut String, x: f32, y: f32) -> std::fmt::Result {
    write!(svg, r#"<g transform="translate({x:.1} {y:.1}) scale(1.08)">"#)?;
    let mut home = Home { svg, light: Light::On };
    home.shine(0., -30., 104.)?;
    home.chimney(30., -66.)?;
    home.long(16., 88., 34., 29., "#d9cfe2", "#3a2b62")?;
    home.gable(-22., 50., 42., 27., "#eee6ee", "#3a2b62")?;
    home.window(-39., -34., 13., 15.)?;
    home.window(-18., -34., 13., 15.)?;
    home.window(-26.5, -56., 9., 10.)?;
    home.window(27., -25., 12., 12.)?;
    home.window(43., -25., 12., 12.)?;
    home.door(9., 12.)?;
    svg.write_str("</g>")
}

/// Draws the parts of one, from the back to the front. The ground is at 0.
struct Home<'a> {
    svg: &'a mut String,
    light: Light,
}

impl Home<'_> {
    fn is_lit(&self) -> bool {
        self.light == Light::On
    }

    /// The light around it, and on the ground before it.
    fn shine(&mut self, x: f32, y: f32, reach: f32) -> std::fmt::Result {
        if !self.is_lit() {
            return Ok(());
        }
        write!(
            self.svg,
            r##"<circle cx="{x}" cy="{y}" r="{reach}" fill="url(#warm)" opacity=".5"/><ellipse cx="{x}" cy="4" rx="{:.1}" ry="9" fill="url(#warm)"/>"##,
            reach * 0.95,
        )
    }

    fn chimney(&mut self, x: f32, top: f32) -> std::fmt::Result {
        if self.is_lit() {
            let from = top - 1.;
            write!(
                self.svg,
                r##"<path d="M{:.1},{from} c-5,-9 6,-13 1,-22 c-4,-8 3,-12 5,-16 c3,6 1,10 4,17 c4,9 -5,12 -3,21Z" fill="url(#smoke)"/>"##,
                x + 1.,
            )?;
        }
        write!(self.svg, r##"<rect x="{x}" y="{top}" width="8" height="26" rx="1" fill="#231c47"/>"##)
    }

    /// Seen from the side with the gable.
    fn gable(&mut self, x: f32, wide: f32, high: f32, roof: f32, walls: &str, tiles: &str) -> std::fmt::Result {
        let (left, right, up) = (x - wide / 2., x + wide / 2., -high - roof);
        let (out, down) = (6., 6. * roof / (wide / 2.));
        write!(
            self.svg,
            r##"<path d="M{left},0 V{eaves} L{x},{up} L{right},{eaves} V0Z" fill="{walls}"/><path d="M{x},{up} L{right},{eaves} V0 H{x}Z" fill="#1a1c4c" opacity=".16"/><path d="M{},{:.1} L{x},{up} L{},{:.1}" fill="none" stroke="{tiles}" stroke-width="5" stroke-linecap="round" stroke-linejoin="round"/>"##,
            left - out,
            down - high,
            right + out,
            down - high,
            eaves = -high,
        )
    }

    /// Seen from the long side.
    fn long(&mut self, x: f32, wide: f32, high: f32, roof: f32, walls: &str, tiles: &str) -> std::fmt::Result {
        let (left, right) = (x - wide / 2., x + wide / 2.);
        write!(
            self.svg,
            r##"<rect x="{left}" y="{:.1}" width="{wide}" height="{:.1}" fill="{walls}"/><path d="M{:.1},{:.1} L{:.1},{:.1} H{:.1} L{:.1},{:.1}Z" fill="{tiles}" stroke="{tiles}" stroke-width="3" stroke-linejoin="round"/><rect x="{left}" y="{:.1}" width="{wide}" height="3.500" fill="#1a1c4c" opacity=".22"/>"##,
            -high,
            high,
            left - 5.,
            -high,
            left + 9.,
            -high - roof,
            right - 9.,
            right + 5.,
            -high,
            1.5 - high,
        )
    }

    fn window(&mut self, x: f32, y: f32, wide: f32, high: f32) -> std::fmt::Result {
        let fill = if self.is_lit() { "url(#pane)" } else { "#252d62" };
        let bars = if self.is_lit() { "#b9763f" } else { "#3a4380" };
        if self.is_lit() {
            write!(
                self.svg,
                r##"<circle cx="{:.1}" cy="{:.1}" r="{:.1}" fill="url(#warm)" opacity=".8"/>"##,
                x + wide / 2.,
                y + high / 2.,
                wide * 1.5,
            )?;
        }
        write!(
            self.svg,
            r##"<rect x="{x}" y="{y}" width="{wide}" height="{high}" rx="1.200" fill="{fill}"/><path d="M{:.1},{y} v{high} M{x},{:.1} h{wide}" stroke="{bars}" stroke-width="1" opacity=".7"/>"##,
            x + wide / 2.,
            y + high * 0.45,
        )
    }

    fn door(&mut self, x: f32, wide: f32) -> std::fmt::Result {
        let high = 19.;
        write!(
            self.svg,
            r##"<path d="M{x},0 V{:.1} q0,-3 3,-3 h{:.1} q3,0 3,3 V0Z" fill="#33285a"/><circle cx="{:.1}" cy="-8.500" r="1" fill="#e8c890"/>"##,
            3. - high,
            wide - 6.,
            x + wide - 2.6,
        )
    }
}
