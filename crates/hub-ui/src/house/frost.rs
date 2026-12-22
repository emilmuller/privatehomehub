//! Takes the picture out of focus. gpui cannot blur what is behind an element, but everything here is in front of the
//! same picture, so one blurred copy of it does.

use std::sync::Arc;

use gpui_kit::{Hsla, RenderImage, Rgba};

use super::scene::random;

type Pixel = [f32; 3];

/// Width of the picture while it is blurred. Nothing finer than this survives anyway.
const COARSE: usize = 160;
/// Width of what is shown. The window stretches it, which shows no edges because there are none.
const SHOWN: usize = 480;

/// The picture with its lights on, blurred, behind some mist.
pub fn frost(scene: &RenderImage, lights: &RenderImage, mist: Hsla) -> Arc<RenderImage> {
    let size = scene.size(0);
    let (width, height) = (size.width.0 as usize, size.height.0 as usize);
    let coarse = (COARSE, (COARSE * height / width.max(1)).max(1));
    let mut pixels = shrink(scene, lights, (width, height), coarse);
    for _ in 0..3 {
        pixels = blur(&pixels, coarse, 6);
    }
    let shown = (SHOWN, SHOWN * coarse.1 / COARSE);
    Arc::new(misty(&pixels, coarse, shown, mist.into()))
}

/// Pictures hold blue, green, red and opacity.
fn shrink(scene: &RenderImage, lights: &RenderImage, from: (usize, usize), to: (usize, usize)) -> Vec<Pixel> {
    let (Some(scene), Some(lights)) = (scene.as_bytes(0), lights.as_bytes(0)) else {
        return vec![[0.; 3]; to.0 * to.1];
    };
    // A few samples per pixel are plenty for something that gets blurred.
    const SAMPLES: usize = 4;
    let mut pixels = Vec::with_capacity(to.0 * to.1);
    for y in 0..to.1 {
        for x in 0..to.0 {
            let mut sum = [0.; 3];
            for i in 0..SAMPLES * SAMPLES {
                let column = (x * SAMPLES + i % SAMPLES) * from.0 / (to.0 * SAMPLES);
                let row = (y * SAMPLES + i / SAMPLES) * from.1 / (to.1 * SAMPLES);
                let at = (row * from.0 + column) * 4;
                let light = f32::from(lights[at + 3]) / 255.;
                for (channel, sum) in sum.iter_mut().enumerate() {
                    *sum += f32::from(scene[at + channel]) * (1. - light) + f32::from(lights[at + channel]) * light;
                }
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

fn misty(pixels: &[Pixel], from: (usize, usize), to: (usize, usize), mist: Rgba) -> RenderImage {
    let fog = [mist.b, mist.g, mist.r].map(|channel| channel * 255.);
    let at = |x: usize, y: usize| pixels[y.min(from.1 - 1) * from.0 + x.min(from.0 - 1)];
    let picture = image::RgbaImage::from_fn(to.0 as u32, to.1 as u32, |x, y| {
        let place = |i: u32, to: usize, from: usize| ((i as f32 + 0.5) * from as f32 / to as f32 - 0.5).max(0.);
        let (left, top) = (place(x, to.0, from.0), place(y, to.1, from.1));
        let (column, row) = (left as usize, top as usize);
        let (across, down) = (left.fract(), top.fract());
        // Without a little noise, such soft colours show bands.
        let noise = random(y * to.0 as u32 + x, 7) as f32 - 0.5;
        let mut pixel = [255; 4];
        for channel in 0..3 {
            let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
            let upper = mix(at(column, row)[channel], at(column + 1, row)[channel], across);
            let lower = mix(at(column, row + 1)[channel], at(column + 1, row + 1)[channel], across);
            let color = mix(mix(upper, lower, down), fog[channel], mist.a);
            pixel[channel] = (color + noise).round().clamp(0., 255.) as u8;
        }
        image::Rgba(pixel)
    });
    RenderImage::new(vec![image::Frame::new(picture)])
}
