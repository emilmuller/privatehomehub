//! Made-up pictures, for trying things without a camera.

use crate::{Image, Offer};

/// After so many pictures, everything is where it was in the beginning. So they can go around without a jump, which would
/// look like a mistake of whatever is being tried.
pub const ROUND: u32 = 120;

/// A picture with soft colors, fine patterns and things that move, `n` pictures after the beginning.
pub fn picture(width: u32, height: u32, n: u32) -> Image {
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    let time = n as f32 / 60.0;
    let unit = height as f32 / 9.0;
    let mark = mark(height);
    // A head that sways, and a ball that crosses the picture, both once in two seconds.
    let sway = time * std::f32::consts::PI;
    let head = (width as f32 / 2.0 + sway.sin() * unit * 0.6, height as f32 * 0.45 + sway.cos() * unit * 0.2);
    let ball = ((time * 0.5).fract() * width as f32, height as f32 * 0.8);
    let is_near = |(x, y): (f32, f32), at: (f32, f32), size: f32| (x - at.0).powi(2) + (y - at.1).powi(2) < size * size;
    for y in 0..height {
        for x in 0..width {
            let at = (x as f32, y as f32);
            // The same grain in every place of a thing, as on wool or wood.
            let grain = |x: u32, y: u32| {
                let mixed = (x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263)).wrapping_mul(1_274_126_177);
                (mixed >> 28) as f32
            };
            // Its number in the corner, in black and white, so that one can tell how long a picture took.
            let [red, green, blue] = if y < mark && x < mark * 8 {
                [if n >> (x / mark) & 1 == 1 { 235.0 } else { 20.0 }; 3]
            } else if is_near(at, ball, unit * 0.6) {
                [230.0, 120.0, 40.0]
            } else if is_near(at, head, unit * 2.0) {
                let (inside_x, inside_y) = ((at.0 - head.0) / unit, (at.1 - head.1) / unit);
                let light = 200.0 - inside_x * 22.0 - inside_y * 14.0;
                let grain = grain((at.0 - head.0 + 4096.0) as u32, (at.1 - head.1 + 4096.0) as u32) * 0.8;
                [light + grain, light * 0.8 + grain, light * 0.68 + grain]
            } else {
                let stripes = if y < height / 6 && (x / 3) % 2 == 0 { 40.0 } else { 0.0 };
                let (across, down) = (at.0 / width as f32, at.1 / height as f32);
                [40.0 + across * 60.0 + stripes, 60.0 + down * 70.0 + stripes, 90.0 + across * 50.0 + grain(x, y)]
            };
            data.extend([blue as u8, green as u8, red as u8, 255]);
        }
    }
    Image { width, height, data }
}

/// How large each of the squares is that tell the number of a picture.
fn mark(height: u32) -> u32 {
    height / 20
}

/// Made-up screens and windows to share, with sizes as different as those of real ones.
const OFFERS: [(&str, u32, u32); 7] = [
    ("Entire screen", 1920, 1080),
    ("Summer holiday - Word", 1500, 1000),
    ("Photos", 1280, 720),
    ("How to build a treehouse in one weekend, with a drawing for every step - Google Chrome", 1600, 900),
    ("Calculator", 320, 500),
    ("Notes", 900, 260),
    ("Music", 0, 0),
];

pub fn offers() -> Vec<Offer> {
    let offer = |(n, (name, ..)): (usize, &(&str, u32, u32))| Offer {
        id: n.to_string(),
        name: (*name).into(),
        is_window: n > 0,
        program: None,
    };
    OFFERS.iter().enumerate().map(offer).collect()
}

/// How one of the made-up offers looks at the moment. The last one is minimized.
pub fn glimpse(id: &str, width: u32, height: u32, n: u32) -> Option<Image> {
    let (_, wide, high) = OFFERS.get(id.parse::<usize>().ok()?).filter(|(_, wide, _)| *wide > 0)?;
    let zoom = f64::min(f64::from(width) / f64::from(*wide), f64::from(height) / f64::from(*high)).min(1.);
    let small = |length: &u32| (f64::from(*length) * zoom).round() as u32;
    Some(picture(small(wide), small(high), n))
}

/// The last eight bits of the number of a made-up picture, however often it was compressed and scaled.
pub fn number(image: &Image) -> u32 {
    let mark = mark(image.height);
    let is_white = |n: &u32| {
        let at = ((mark / 2 * image.width + n * mark + mark / 2) * 4) as usize;
        image.data.get(at).is_some_and(|blue| *blue > 128)
    };
    (0..8).filter(is_white).map(|n| 1 << n).sum()
}

/// How close two pictures are, in dB. From about 40 on, nobody sees a difference.
pub fn likeness(one: &Image, other: &Image) -> f64 {
    let wrong: u64 = one.data.iter().zip(&other.data).map(|(a, b)| u64::from(a.abs_diff(*b)).pow(2)).sum();
    // Every fourth number is the opacity.
    let mean = wrong as f64 / (one.data.len().max(4) as f64 * 0.75);
    10.0 * (255.0 * 255.0 / mean.max(1e-9)).log10()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_know_their_number() {
        for n in [0, 1, 77, 119, 255] {
            assert_eq!(number(&picture(320, 180, n)), n);
        }
        assert!(likeness(&picture(320, 180, 1), &picture(320, 180, 1)) > 100.0);
    }

    #[test]
    fn pictures_go_around_without_a_jump() {
        let below_the_number = |n| {
            let Image { width, height, data } = picture(320, 180, n);
            Image { width, height, data: data[(width * mark(height) * 4) as usize..].into() }
        };
        assert!(likeness(&below_the_number(0), &below_the_number(ROUND)) > 60.0);
    }
}
