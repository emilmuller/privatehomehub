//! Makes a square out of whatever a website has, so that all logos look as if they belonged together.

use std::io::Cursor;

use image::{
    DynamicImage, GenericImageView, ImageFormat, Rgba, RgbaImage,
    imageops::{self, FilterType},
};
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg::{ImageHrefResolver, Options, Tree},
};
use serde::{Deserialize, Serialize};

/// Pixels along each side of the largest one. Nobody sees a logo larger than that.
const SIDE: u32 = 192;
/// Anything smaller is a blur where people look at it.
const SMALLEST: u32 = 24;
/// Sharp in a list from this size on. A smaller one is only for companies that have nothing better.
const SHARP: u32 = 48;
/// A drawing with more in it than this is no logo, in bytes.
const MOST_DRAWING: usize = 1 << 20;
/// How many times as long as it is wide something can be. In a name written out, nobody could read the letters.
const LONGEST: f32 = 2.2;
/// So little that nobody misses what is cut off to make a square of it.
const SQUARE: f32 = 1.25;
/// How much of the square something without a background of its own takes.
const MARK: f32 = 0.7;
/// From here on, something counts as there, and as solid.
const THERE: u8 = 24;
const SOLID: u8 = 232;
const WHITE: Rgba<u8> = Rgba([255, 255, 255, 255]);
/// Behind what is white itself.
const DARK: Rgba<u8> = Rgba([44, 44, 48, 255]);

/// What a logo looks like from far away, to find the same one elsewhere.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Print(Vec<u8>);

impl Print {
    const SIDE: u32 = 16;

    fn of(logo: &RgbaImage) -> Self {
        let small = imageops::resize(logo, Self::SIDE, Self::SIDE, FilterType::Triangle);
        Self(small.pixels().flat_map(|pixel| [pixel[0], pixel[1], pixel[2]]).collect())
    }

    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self(bytes.to_vec())
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// How far each number is from the middle of all of them.
    fn waves(&self) -> impl Iterator<Item = f32> + '_ {
        let middle = self.0.iter().map(|value| f32::from(*value)).sum::<f32>() / self.0.len().max(1) as f32;
        self.0.iter().map(move |value| f32::from(*value) - middle)
    }

    /// Whether there is nothing to see.
    fn is_empty(&self) -> bool {
        self.waves().map(|wave| wave * wave).sum::<f32>() / (self.0.len().max(1) as f32) < 9.
    }

    /// Whether people would say that it is the same picture. Two companies never have the same logo, so one of them only
    /// pretends, or both have what came with the program that made their website.
    pub fn is_like(&self, other: &Self) -> bool {
        if self.0.len() != other.0.len() {
            return false;
        }
        let (mut both, mut one, mut two, mut apart) = (0., 0., 0., 0.);
        for ((a, b), (x, y)) in self.waves().zip(other.waves()).zip(self.0.iter().zip(&other.0)) {
            both += a * b;
            one += a * a;
            two += b * b;
            apart += f32::from(x.abs_diff(*y));
        }
        both > 0.95 * (one * two).sqrt() && apart / (self.0.len() as f32) < 16.
    }
}

/// A logo as it is shown.
#[derive(Debug, PartialEq, Eq)]
pub struct Drawn {
    pub png: Vec<u8>,
    pub print: Print,
    pub is_sharp: bool,
}

/// Nothing if this is no picture, too small, too wide, or empty.
pub fn draw(content: &[u8]) -> Option<Drawn> {
    let picture = if is_drawing(content) { drawing(content)? } else { hub_media::open(content).ok()?.into_rgba8() };
    let (_, _, width, height) = there(&picture)?;
    let is_sharp = width.max(height) >= SHARP;
    let logo = square(picture)?;
    let print = Print::of(&logo);
    if print.is_empty() {
        return None;
    }
    let mut png = Vec::new();
    DynamicImage::from(logo).into_rgb8().write_to(&mut Cursor::new(&mut png), ImageFormat::Png).ok()?;
    Some(Drawn { png, print, is_sharp })
}

fn is_drawing(content: &[u8]) -> bool {
    let start = String::from_utf8_lossy(&content[..content.len().min(4096)]).to_lowercase();
    start.trim_start_matches('\u{feff}').trim_start().starts_with('<') && start.contains("<svg")
}

fn drawing(content: &[u8]) -> Option<RgbaImage> {
    if content.len() > MOST_DRAWING {
        return None;
    }
    // It could name any file of this computer.
    let nothing_else = ImageHrefResolver { resolve_string: Box::new(|_, _| None), ..ImageHrefResolver::default() };
    let options = Options { image_href_resolver: nothing_else, ..Options::default() };
    let tree = Tree::from_data(content, &options).ok()?;
    let (width, height) = (tree.size().width(), tree.size().height());
    // Drawn larger, so that what is around it can be cut off.
    let scale = (SIDE * 2) as f32 / width.max(height).max(0.01);
    let mut drawn = Pixmap::new((width * scale).ceil() as u32, (height * scale).ceil() as u32)?;
    resvg::render(&tree, Transform::from_scale(scale, scale), &mut drawn.as_mut());
    let pixels = drawn.pixels().iter().map(|pixel| pixel.demultiply());
    let pixels = pixels.flat_map(|pixel| [pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()]).collect();
    RgbaImage::from_raw(drawn.width(), drawn.height(), pixels)
}

/// Whatever is solid up to its edges fills the square. Anything else gets a ground that it stands out from.
fn square(picture: RgbaImage) -> Option<RgbaImage> {
    let (left, top, width, height) = there(&picture)?;
    let (long, short) = (width.max(height) as f32, width.min(height) as f32);
    if long < SMALLEST as f32 || long > LONGEST * short {
        return None;
    }
    let mark = imageops::crop_imm(&picture, left, top, width, height).to_image();
    let side = |share: f32| ((long / share) as u32).min(SIDE);
    if let Some(ground) = ground(&mark).filter(|_| long <= SQUARE * short) {
        let side = side(1.);
        let mut whole = RgbaImage::from_pixel(width, height, ground);
        imageops::overlay(&mut whole, &mark, 0, 0);
        let (short, x, y) = (width.min(height), width.saturating_sub(height) / 2, height.saturating_sub(width) / 2);
        let whole = imageops::crop_imm(&whole, x, y, short, short).to_image();
        return Some(imageops::resize(&whole, side, side, FilterType::Lanczos3));
    }
    let side = side(MARK);
    let mark =
        DynamicImage::from(mark).resize((side as f32 * MARK) as u32, (side as f32 * MARK) as u32, FilterType::Lanczos3);
    let mut whole = RgbaImage::from_pixel(side, side, if is_light(&mark) { DARK } else { WHITE });
    imageops::overlay(&mut whole, &mark, i64::from(side - mark.width()) / 2, i64::from(side - mark.height()) / 2);
    Some(whole)
}

/// Where there is anything to see: from the left, from the top, the width and the height.
fn there(picture: &RgbaImage) -> Option<(u32, u32, u32, u32)> {
    let (mut left, mut top, mut right, mut bottom) = (u32::MAX, u32::MAX, 0, 0);
    for (x, y, _) in picture.enumerate_pixels().filter(|(.., pixel)| pixel[3] > THERE) {
        (left, top, right, bottom) = (left.min(x), top.min(y), right.max(x), bottom.max(y));
    }
    (left <= right).then(|| (left, top, right - left + 1, bottom - top + 1))
}

/// The color to go on with in the corners, if the picture is solid everywhere else.
fn ground(mark: &RgbaImage) -> Option<Rgba<u8>> {
    let (width, height) = mark.dimensions();
    let solid = mark.pixels().filter(|pixel| pixel[3] > SOLID).count();
    // A circle takes 79 % of its square, and an icon with round corners more than 90 %.
    if (solid as f32) < 0.88 * (width * height) as f32 {
        return None;
    }
    // Just inside of the edges, which can be a little see-through.
    let (x, y) = (width / 24 + 1, height / 24 + 1);
    let middles = [(width / 2, y), (width / 2, height - 1 - y), (x, height / 2), (width - 1 - x, height / 2)];
    let at = middles.map(|(x, y)| *mark.get_pixel(x, y));
    at.iter().all(|pixel| pixel[3] > SOLID).then(|| Rgba([at[0][0], at[0][1], at[0][2], 255]))
}

/// Whether nobody would see it on white.
fn is_light(mark: &DynamicImage) -> bool {
    let (mut all, mut dark) = (0_f32, 0_f32);
    for (.., Rgba([red, green, blue, alpha])) in mark.pixels() {
        let alpha = f32::from(alpha) / 255.;
        all += alpha;
        let light = 0.21 * f32::from(red) + 0.72 * f32::from(green) + 0.07 * f32::from(blue);
        dark += if light < 215. { alpha } else { 0. };
    }
    dark < 0.08 * all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn svg(inside: &str) -> Vec<u8> {
        format!("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 100 100'>{inside}</svg>").into_bytes()
    }

    fn drawn(inside: &str) -> RgbaImage {
        image::load_from_memory(&draw(&svg(inside)).unwrap().png).unwrap().into_rgba8()
    }

    #[test]
    fn a_logo_fills_the_square_or_stands_on_a_ground() {
        // An icon with round corners, which would be white in the corners otherwise.
        let tile =
            drawn("<rect width='100' height='100' rx='18' fill='#c00'/><circle cx='50' cy='50' r='20' fill='#fff'/>");
        assert_eq!((tile.dimensions(), tile.get_pixel(0, 0)), ((SIDE, SIDE), &Rgba([204, 0, 0, 255])));
        // Something without a ground, once in black and once in white.
        let mark = drawn("<circle cx='50' cy='50' r='40'/>");
        assert_eq!((mark.get_pixel(2, 2), mark.get_pixel(128, 128)), (&WHITE, &Rgba([0, 0, 0, 255])));
        assert_eq!(drawn("<circle cx='50' cy='50' r='40' fill='#fff'/>").get_pixel(2, 2), &DARK);
        // A tall letter is there as a whole.
        let letter = drawn("<rect x='30' width='50' height='100' fill='#c00'/>");
        let red = |y: u32| letter.get_pixel(SIDE / 2, y) == &Rgba([204, 0, 0, 255]);
        assert_eq!([2, 40, 150, 189].map(red), [false, true, true, false]);
    }

    #[test]
    fn what_nobody_would_recognize_is_no_logo() {
        for nothing in [
            svg(""),
            svg("<rect width='100' height='100' fill='#fff'/>"),
            svg("<rect width='100' height='20' fill='#c00'/>"),
            svg("<image href='/etc/hostname' width='100' height='100'/>"),
            b"<html><svg".to_vec(),
            b"nothing".to_vec(),
        ] {
            assert_eq!(draw(&nothing), None);
        }
        let icon = |side: u32| {
            let mut icon = Vec::new();
            let picture = RgbaImage::from_fn(side, side, |x, _| Rgba([(x * 255 / side) as u8, 0, 0, 255]));
            picture.write_to(&mut Cursor::new(&mut icon), ImageFormat::Png).unwrap();
            draw(&icon).map(|drawn| drawn.is_sharp)
        };
        assert_eq!([16, 32, 64].map(icon), [None, Some(false), Some(true)]);
    }

    #[test]
    fn the_same_logo_is_found_again() {
        let print = |inside: &str| draw(&svg(inside)).unwrap().print;
        let one = print("<rect width='100' height='100' fill='#0a58ca'/><path d='M20 80 50 20 80 80z' fill='#fff'/>");
        let copy =
            print("<rect width='100' height='100' fill='#0b5acc'/><path d='M21 80 50 21 79 80z' fill='#fefefe'/>");
        let other =
            print("<rect width='100' height='100' fill='#0a58ca'/><circle cx='50' cy='50' r='30' fill='#fff'/>");
        let red = print("<rect width='100' height='100' fill='#c01020'/><path d='M20 80 50 20 80 80z' fill='#fff'/>");
        assert!(one.is_like(&copy) && !one.is_like(&other) && !one.is_like(&red));
    }
}
