//! Takes the picture out of focus. gpui cannot blur what is behind an element, but everything here is in front of the
//! same picture, so one blurred copy of it does.

use std::sync::Arc;

use gpui_kit::RenderImage;

type Pixel = [f32; 3];

/// Width of the picture while it is blurred. Nothing finer than this survives anyway.
const COARSE: usize = 160;
/// Width of what is shown. The window stretches it, which shows no edges because there are none.
const SHOWN: usize = 480;

/// The picture as it is behind glass, and how bright it is where words go.
pub struct Frost {
    pub picture: Arc<RenderImage>,
    /// From 0 to 1, in the upper left part.
    pub brightness: f32,
}

/// How a picture lies in a window: it fills the upper part, and what is below that shows it upside down, like water.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lie {
    pub width: f32,
    pub height: f32,
    /// Where the picture ends.
    pub end: f32,
}

pub fn frost(picture: &RenderImage, lie: Lie) -> Frost {
    let coarse = (COARSE, ((COARSE as f32 * lie.height / lie.width.max(1.)) as usize).clamp(1, 4 * COARSE));
    let mut pixels = shrink(picture, lie, coarse);
    let brightness = brightness(&pixels, coarse, lie);
    for _ in 0..3 {
        pixels = blur(&pixels, coarse, 6);
    }
    let shown = (SHOWN, SHOWN * coarse.1 / COARSE);
    Frost { picture: Arc::new(enlarge(&pixels, coarse, shown)), brightness }
}

fn brightness(pixels: &[Pixel], (width, height): (usize, usize), lie: Lie) -> f32 {
    let rows = ((height as f32 * lie.end / lie.height * 0.6) as usize).clamp(1, height);
    let columns = width * 55 / 100;
    let part = pixels.chunks(width).take(rows).flat_map(|row| &row[..columns]);
    let light: f32 = part.map(|[blue, green, red]| 0.0722 * blue + 0.7152 * green + 0.2126 * red).sum();
    light / (rows * columns) as f32 / 255.
}

/// Pictures hold blue, green, red and opacity.
fn shrink(picture: &RenderImage, lie: Lie, to: (usize, usize)) -> Vec<Pixel> {
    let size = picture.size(0);
    let (wide, high) = (size.width.0 as f32, size.height.0 as f32);
    let Some(bytes) = picture.as_bytes(0).filter(|_| wide > 0. && high > 0.) else {
        return vec![[0.; 3]; to.0 * to.1];
    };
    // The same as "cover" does with the picture itself.
    let zoom = (lie.width / wide).max(lie.end / high);
    let (left, top) = ((wide - lie.width / zoom) / 2., (high - lie.end / zoom) / 2.);
    // A few samples per pixel are plenty for something that gets blurred.
    const SAMPLES: usize = 4;
    let mut pixels = Vec::with_capacity(to.0 * to.1);
    for y in 0..to.1 {
        for x in 0..to.0 {
            let mut sum = [0.; 3];
            for i in 0..SAMPLES * SAMPLES {
                let part = |at: usize, step: usize, whole: usize, length: f32| {
                    (at as f32 + (step as f32 + 0.5) / SAMPLES as f32) / whole as f32 * length
                };
                let across = part(x, i % SAMPLES, to.0, lie.width);
                let down = part(y, i / SAMPLES, to.1, lie.height);
                let down = if down > lie.end { (2. * lie.end - down).max(0.) } else { down };
                let column = (left + across / zoom).clamp(0., wide - 1.) as usize;
                let row = (top + down / zoom).clamp(0., high - 1.) as usize;
                let at = (row * wide as usize + column) * 4;
                sum.iter_mut().zip(&bytes[at..]).for_each(|(sum, byte)| *sum += f32::from(*byte));
            }
            pixels.push(sum.map(|sum| sum / (SAMPLES * SAMPLES) as f32));
        }
    }
    pixels
}

/// The average of everything within `reach`, first across and then down. Three times in a row looks like a lens.
fn blur(pixels: &[Pixel], (width, height): (usize, usize), reach: isize) -> Vec<Pixel> {
    let pass = |pixels: &[Pixel], (dx, dy): (isize, isize)| -> Vec<Pixel> {
        let at = |x: isize, y: isize| {
            pixels[y.clamp(0, height as isize - 1) as usize * width + x.clamp(0, width as isize - 1) as usize]
        };
        let mut result = Vec::with_capacity(pixels.len());
        for y in 0..height as isize {
            for x in 0..width as isize {
                let mut sum = [0.; 3];
                for step in -reach..=reach {
                    let pixel = at(x + dx * step, y + dy * step);
                    (0..3).for_each(|channel| sum[channel] += pixel[channel]);
                }
                result.push(sum.map(|sum| sum / (2 * reach + 1) as f32));
            }
        }
        result
    };
    pass(&pass(pixels, (1, 0)), (0, 1))
}

/// Blurring takes some of the colour away, and glass brings it back.
const VIVID: f32 = 1.35;

fn enlarge(pixels: &[Pixel], from: (usize, usize), to: (usize, usize)) -> RenderImage {
    let at = |x: usize, y: usize| pixels[y.min(from.1 - 1) * from.0 + x.min(from.0 - 1)];
    let picture = image::RgbaImage::from_fn(to.0 as u32, to.1 as u32, |x, y| {
        let place = |i: u32, to: usize, from: usize| ((i as f32 + 0.5) * from as f32 / to as f32 - 0.5).max(0.);
        let (left, top) = (place(x, to.0, from.0), place(y, to.1, from.1));
        let (column, row) = (left as usize, top as usize);
        let (across, down) = (left.fract(), top.fract());
        // Without a little noise, such soft colours show bands.
        let noise = random(y * to.0 as u32 + x, 7) as f32 - 0.5;
        let mut color = [0.; 3];
        for (channel, color) in color.iter_mut().enumerate() {
            let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
            let upper = mix(at(column, row)[channel], at(column + 1, row)[channel], across);
            let lower = mix(at(column, row + 1)[channel], at(column + 1, row + 1)[channel], across);
            *color = mix(upper, lower, down);
        }
        let grey = color.iter().sum::<f32>() / 3.;
        let [blue, green, red] =
            color.map(|channel| (grey + (channel - grey) * VIVID + noise).round().clamp(0., 255.) as u8);
        image::Rgba([blue, green, red, 255])
    });
    RenderImage::new(vec![image::Frame::new(picture)])
}

/// The same every time, for the same place in a picture.
fn random(index: u32, salt: u32) -> f64 {
    let mut n = u64::from(index) << 32 | u64::from(salt);
    n = n.wrapping_add(0x9e37_79b9_7f4a_7c15);
    n = (n ^ (n >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    n = (n ^ (n >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (n ^ (n >> 31)) as f64 / u64::MAX as f64
}
