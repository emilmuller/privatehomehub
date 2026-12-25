//! What a picture is like, apart from what it shows.

use image::{DynamicImage, GrayImage, Rgb, imageops::FilterType};

/// Measured to find photos that go well with words and buttons on them.
#[derive(Debug, Clone, PartialEq)]
pub struct Looks {
    /// The strongest edges, from 0 for a blur to 1. A sharp face in front of a blurred garden is sharp.
    pub sharp: f32,
    /// How much goes on in the upper left, where a sky is if there is one. A calm sky is close to 0, a tree in winter over 0.3.
    pub unrest: f32,
    /// How light it is there, from 0 to 1.
    pub light: f32,
    /// Where most is going on, as shares of the width and the height.
    pub focus: (f32, f32),
    /// To recognise copies of it, see [`is_copy`]. Empty if there is no picture.
    pub print: Vec<u8>,
}

/// How many squares there are in a print in each direction, and how many for the colours.
const SQUARES: usize = 16;
const COLOURS: usize = 8;

pub fn looks(picture: &DynamicImage) -> Looks {
    // Every picture at the same size, or a large one would seem to have softer edges.
    let gray = picture.resize(1000, 1000, FilterType::Triangle).to_luma8();
    let mut edges = [0_u32; 256];
    for y in 1..gray.height().saturating_sub(1) {
        for x in 1..gray.width() - 1 {
            let at = |x, y| i32::from(gray[(x, y)][0]);
            let edge = 4 * at(x, y) - at(x - 1, y) - at(x + 1, y) - at(x, y - 1) - at(x, y + 1);
            edges[(edge.unsigned_abs() / 2).min(255) as usize] += 1;
        }
    }
    // One in two hundred, because a photo does not have to be sharp everywhere.
    let mut left = edges.iter().sum::<u32>() / 200;
    let strongest = (0..256).rev().find(|n| {
        let enough = edges[*n] > left;
        left = left.saturating_sub(edges[*n]);
        enough
    });
    let sharp = strongest.unwrap_or(0) as f32 / 100.;

    let small = DynamicImage::from(gray).resize(240, 240, FilterType::Triangle).to_luma8();
    let (unrest, light) = corner(&small);
    Looks { sharp: sharp.min(1.), unrest, light, focus: focus(picture), print: print(picture) }
}

/// Finds what somebody would look at first, without knowing what it is: fine edges, skin and strong colours. After the
/// idea of <https://github.com/jwagner/smartcrop.js>, but for one point that goes with a frame of any shape.
fn focus(picture: &DynamicImage) -> (f32, f32) {
    let small = picture.resize(96, 96, FilterType::Triangle).to_rgb8();
    let (width, height) = (small.width(), small.height());
    let light = |x: u32, y: u32| {
        let [red, green, blue] = small[(x.min(width - 1), y.min(height - 1))].0.map(f32::from);
        (0.299 * red + 0.587 * green + 0.114 * blue) / 255.
    };
    let (mut across, mut down) = (vec![0.; width as usize], vec![0.; height as usize]);
    for (x, y, pixel) in small.enumerate_pixels() {
        let around = [light(x.saturating_sub(1), y), light(x + 1, y), light(x, y.saturating_sub(1)), light(x, y + 1)];
        let edge = (4. * light(x, y) - around.iter().sum::<f32>()).abs().min(1.);
        let interest = edge + 0.5 * skin(pixel) + 0.15 * colour(pixel);
        across[x as usize] += interest;
        down[y as usize] += interest;
    }
    // Most people put what matters in the middle, and heads above it.
    (densest(&across, 0.5), densest(&down, 0.45))
}

/// Around which place the most is, as a share of the length. If it is the same everywhere, that is `usual`.
fn densest(line: &[f32], usual: f32) -> f32 {
    const REACH: f32 = 0.3;
    let place = |at: usize| (at as f32 + 0.5) / line.len() as f32;
    let around = |middle: f32| {
        let near =
            line.iter().enumerate().map(|(at, much)| much * (1. - ((place(at) - middle) / REACH).powi(2)).max(0.));
        near.sum::<f32>() * (1. - 0.5 * (middle - usual).abs())
    };
    let places = (0..line.len()).map(place).map(|at| (at, around(at)));
    let best = places
        .max_by(|(a, much), (b, more)| much.total_cmp(more).then((b - usual).abs().total_cmp(&(a - usual).abs())));
    best.filter(|(_, much)| *much > 0.).map_or(usual, |(at, _)| at)
}

/// How close a colour is to that of skin, light or dark, from 0 to 1.
fn skin(pixel: &Rgb<u8>) -> f32 {
    const SKIN: [f32; 3] = [0.78, 0.57, 0.44];
    let rgb = pixel.0.map(|part| f32::from(part) / 255.);
    let long = rgb.iter().map(|part| part * part).sum::<f32>().sqrt();
    if long < 0.2 {
        return 0.;
    }
    let off = rgb.iter().zip(SKIN).map(|(part, skin)| (part / long - skin / 1.062).powi(2)).sum::<f32>().sqrt();
    (1. - off / 0.2).max(0.)
}

fn colour(pixel: &Rgb<u8>) -> f32 {
    let (most, least) = (pixel.0.iter().max(), pixel.0.iter().min());
    let (most, least) = (most.map_or(0., |it| f32::from(*it)), least.map_or(0., |it| f32::from(*it)));
    if most < 30. { 0. } else { ((most - least) / most - 0.4).max(0.) / 0.6 }
}

/// The picture in a few squares: first how light they are, then their colours. It stays nearly the same when a program
/// makes the picture smaller or saves it with less quality.
fn print(picture: &DynamicImage) -> Vec<u8> {
    let squares = |side: usize| picture.resize_exact(side as u32, side as u32, FilterType::Triangle).to_rgb8();
    let mix = |pixel: &image::Rgb<u8>, by: [f32; 3], from: f32| {
        let sum: f32 = pixel.0.iter().zip(by).map(|(value, by)| f32::from(*value) * by).sum();
        (from + sum).round().clamp(0., 255.) as u8
    };
    let (light, colours) = (squares(SQUARES), squares(COLOURS));
    let light = light.pixels().map(|pixel| mix(pixel, [0.299, 0.587, 0.114], 0.));
    let blue = colours.pixels().map(|pixel| mix(pixel, [-0.169, -0.331, 0.5], 128.));
    let red = colours.pixels().map(|pixel| mix(pixel, [0.5, -0.419, -0.081], 128.));
    light.chain(blue).chain(red).collect()
}

/// Numbers of which copies have at least one in common, to find them among very many. Others can have one in common too.
pub fn traits(print: &[u8]) -> Vec<i32> {
    if print.len() < SQUARES * SQUARES {
        return Vec::new();
    }
    let half = SQUARES / 2;
    let at = |x: usize, y: usize| -> u32 {
        let square = |dx, dy| u32::from(print[(y * 2 + dy) * SQUARES + x * 2 + dx]);
        square(0, 0) + square(1, 0) + square(0, 1) + square(1, 1)
    };
    let across = (0..half).flat_map(|y| (0..half - 1).map(move |x| (x, y))).map(|(x, y)| at(x, y) < at(x + 1, y));
    let down = (0..half - 1).flat_map(|y| (0..half).map(move |x| (x, y))).map(|(x, y)| at(x, y) < at(x, y + 1));
    let bits: Vec<bool> = across.chain(down).collect();
    let number = |(n, bits): (usize, &[bool])| bits.iter().fold(n as i32, |number, bit| number << 1 | i32::from(*bit));
    bits.chunks(16).enumerate().map(number).collect()
}

/// Whether two prints are of one picture. Two photos that somebody took one after the other are different, unless nothing
/// moved at all.
pub fn is_copy(one: &[u8], other: &[u8]) -> bool {
    let light = SQUARES * SQUARES;
    if one.len() != light + 2 * COLOURS * COLOURS || one.len() != other.len() {
        return false;
    }
    let (light, colours) = (difference(&one[..light], &other[..light]), difference(&one[light..], &other[light..]));
    light.0 <= 1. && light.1 <= 4 && colours.0 <= 1. && colours.1 <= 4
}

/// On average, and the largest one.
fn difference(one: &[u8], other: &[u8]) -> (f32, u8) {
    let each = || one.iter().zip(other).map(|(a, b)| a.abs_diff(*b));
    (each().map(f32::from).sum::<f32>() / one.len() as f32, each().max().unwrap_or(0))
}

fn corner(picture: &GrayImage) -> (f32, f32) {
    let (width, height) = ((picture.width() * 11 / 20).max(2), (picture.height() / 2).max(2));
    let at = |x: u32, y: u32| f32::from(picture[(x.min(picture.width() - 1), y.min(picture.height() - 1))][0]) / 255.;
    let count = (width * height) as f32;
    let all = || (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
    let light = all().map(|(x, y)| at(x, y)).sum::<f32>() / count;
    let spread = (all().map(|(x, y)| (at(x, y) - light).powi(2)).sum::<f32>() / count).sqrt();
    let steps = all().map(|(x, y)| (at(x + 1, y) - at(x, y)).abs() + (at(x, y + 1) - at(x, y)).abs()).sum::<f32>();
    (spread + 2. * steps / count, light)
}

#[cfg(test)]
mod tests {
    use image::{Rgb, RgbImage};

    use super::*;

    #[test]
    fn the_focus_is_where_something_is() {
        // Somebody far up on the left in front of a sky.
        let face = RgbImage::from_fn(600, 900, |x, y| {
            let is_face = (x as f32 - 180.).hypot(y as f32 - 200.) < 90.;
            if !is_face { Rgb([150, 170, 190]) } else { Rgb([205, 150, 115 + (x / 9 % 2 * 30) as u8]) }
        });
        let (x, y) = looks(&face.into()).focus;
        assert!((x - 0.3).abs() < 0.08 && (y - 0.22).abs() < 0.08, "{x} {y}");
        let (x, y) = looks(&RgbImage::from_pixel(900, 600, Rgb([90; 3])).into()).focus;
        assert!((x - 0.5).abs() < 0.02 && (y - 0.45).abs() < 0.02, "{x} {y}");
    }

    #[test]
    fn a_calm_corner_and_sharp_edges() {
        let of = |pixel: fn(u32, u32) -> u8| looks(&RgbImage::from_fn(1200, 800, |x, y| Rgb([pixel(x, y); 3])).into());
        let calm = of(|x, y| {
            if y < 420 {
                90
            } else if (x / 20 + y / 20) % 2 == 0 {
                230
            } else {
                20
            }
        });
        let busy = of(|x, y| {
            if y > 420 {
                90
            } else if (x / 20 + y / 20) % 2 == 0 {
                230
            } else {
                20
            }
        });
        let blurred = of(|x, _| (x / 5) as u8);
        assert!(calm.unrest < 0.02 && busy.unrest > 0.3, "{calm:?} {busy:?}");
        assert!((calm.light - 90. / 255.).abs() < 0.02);
        assert!(calm.sharp > 0.5 && busy.sharp > 0.5 && blurred.sharp < 0.05, "{calm:?} {blurred:?}");
    }
}
