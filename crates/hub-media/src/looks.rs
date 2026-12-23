//! What a picture is like, apart from what it shows.

use image::{DynamicImage, GrayImage, imageops::FilterType};

/// Measured to find photos that go well behind words.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Looks {
    /// The strongest edges, from 0 for a blur to 1. A sharp face in front of a blurred garden is sharp.
    pub sharp: f32,
    /// How much goes on in the upper left, where the words are. A calm sky is close to 0, a tree in winter over 0.3.
    pub unrest: f32,
    /// How light it is there, from 0 to 1.
    pub light: f32,
}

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
    Looks { sharp: sharp.min(1.), unrest, light }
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
