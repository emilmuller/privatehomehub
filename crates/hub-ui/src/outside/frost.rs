//! Takes the picture out of focus. gpui cannot blur what is behind an element, but everything here is in front of the
//! same picture, so one blurred copy of it does.

use std::sync::Arc;

use gpui_kit::{Hsla, RenderImage, Rgba};

type Pixel = [f32; 3];

/// Width of the picture while it is blurred. Nothing finer than this survives anyway.
const COARSE: usize = 160;
/// Width of what is shown. The window stretches it, which shows no edges because there are none.
const SHOWN: usize = 480;

/// The picture as it is behind glass, and what lies over its top.
pub struct Frost {
    pub picture: Arc<RenderImage>,
    pub foot: Option<Foot>,
    /// What makes the title bar easy to read.
    pub shade: Hsla,
}

/// What a picture melts into: at the top there is nothing of it, and then it gets thicker, until only soft and dark
/// colours of the picture are left, on which white words read well.
#[derive(Clone)]
pub struct Foot {
    pub picture: Arc<RenderImage>,
    /// How high it is in the window. It reaches further down than the window, for a page that is pulled up.
    pub height: f32,
    /// What it ends in, for whatever is longer.
    pub ground: Hsla,
}

/// How a picture lies in a window: it fills the upper part, and what is below that shows it upside down, like water.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lie {
    pub width: f32,
    pub height: f32,
    /// Where the picture ends.
    pub end: f32,
    /// Where it begins to melt.
    pub melts: Option<f32>,
    /// How far down in the picture the people are, from 0 to 1.
    pub people: Option<f32>,
}

/// How large a picture is where it fills its part of a window, and what sticks out at the left and at the top.
pub struct Cover {
    pub zoom: f32,
    pub left: f32,
    pub top: f32,
}

impl Lie {
    /// Shows the middle of the picture. If there are people in it, it shows them, so that nobody loses their head in a
    /// wide window.
    pub fn cover(&self, (wide, high): (f32, f32)) -> Cover {
        /// People look best a little above the middle, and what is further down has melted.
        const PEOPLE: f32 = 0.4;
        let zoom = (self.width / wide).max(self.end / high);
        let (out, over) = (wide * zoom - self.width, high * zoom - self.end);
        let top = match self.people {
            Some(people) => (people * high * zoom - PEOPLE * self.end).clamp(0., over.max(0.)),
            None => over / 2.,
        };
        Cover { zoom, left: out / 2., top }
    }
}

/// How far down the words in the title bar reach.
pub const TITLE_BAR: f32 = 40.;

/// From where a picture begins to melt to where nothing of it is left.
pub const MELTS: f32 = 210.;

pub fn frost(picture: &RenderImage, lie: Lie) -> Frost {
    let coarse = (COARSE, ((COARSE as f32 * lie.height / lie.width.max(1.)) as usize).clamp(1, 4 * COARSE));
    let mut pixels = shrink(picture, lie, coarse);
    let shade = shade(&pixels, coarse, lie);
    for _ in 0..3 {
        pixels = blur(&pixels, coarse, 6);
    }
    let shown = (SHOWN, SHOWN * coarse.1 / COARSE);
    let foot = lie.melts.map(|melts| foot(&pixels, coarse, lie, melts));
    Frost { picture: Arc::new(enlarge(&pixels, coarse, shown)), foot, shade }
}

/// No part of the ground below white words is lighter than this, from 0 to 1.
const LIGHTEST: f32 = 0.36;
/// As dark as the ground gets where nothing else is.
const INK: Pixel = [20., 13., 10.];

fn foot(pixels: &[Pixel], coarse: (usize, usize), lie: Lie, melts: f32) -> Foot {
    let height = lie.height + MELTS;
    let shown = (SHOWN, ((SHOWN as f32 * height / lie.width.max(1.)) as usize).clamp(1, 4 * SHOWN));
    let step = height / shown.1 as f32;
    let ground = calm(average(&pixels[pixels.len() - coarse.0..]), 1.);
    let picture = image::RgbaImage::from_fn(shown.0 as u32, shown.1 as u32, |x, y| {
        let down = (y as f32 + 0.5) * step;
        let across = ((x as f32 + 0.5) * coarse.0 as f32 / shown.0 as f32 - 0.5).max(0.);
        // Below the window, the picture turns around once more.
        let there = (melts + down) / lie.height;
        let there = if there > 1. { (2. - there).max(0.) } else { there };
        let color = between(pixels, coarse, across, (there * coarse.1 as f32 - 0.5).max(0.));
        let color = calm(color, ((down - MELTS) / (lie.height - melts).max(1.)).clamp(0., 1.));
        // It ends in one colour, without an edge.
        let last = ((down - height * 0.86) / (height * 0.13)).clamp(0., 1.);
        let noise = random(y * shown.0 as u32 + x, 11) as f32 - 0.5;
        let part = |i: usize| (color[i] + (ground[i] - color[i]) * last + noise).round().clamp(0., 255.) as u8;
        let t = (down / MELTS).min(1.);
        let melted = t * t * (3. - 2. * t) * 255. + noise * if t < 1. { 1. } else { 0. };
        image::Rgba([part(0), part(1), part(2), melted.round().clamp(0., 255.) as u8])
    });
    Foot { picture: Arc::new(RenderImage::new(vec![image::Frame::new(picture)])), height, ground: solid(ground) }
}

/// Dark colours stay as they are, and the lighter one is, the more it is held back. So the ground keeps the colours of
/// the picture, and white words read well on it, whether it shows a night or snow. `down` is 1 at the lower edge, where
/// it is a little darker.
fn calm(color: Pixel, down: f32) -> Pixel {
    let color = vivid(color);
    let light = lightness(color) / 255.;
    let held = LIGHTEST * (1. - (-1.1 * light / LIGHTEST).exp());
    let part = held / light.max(0.001);
    let ink = 0.16 + 0.22 * down;
    std::array::from_fn(|i| color[i] * part * (1. - ink) + INK[i] * ink)
}

fn average(pixels: &[Pixel]) -> Pixel {
    let sum = pixels.iter().fold([0.; 3], |sum: Pixel, pixel| std::array::from_fn(|i| sum[i] + pixel[i]));
    sum.map(|sum| sum / pixels.len() as f32)
}

fn solid(color: Pixel) -> Hsla {
    let [blue, green, red] = color.map(|part| part / 255.);
    Rgba { r: red, g: green, b: blue, a: 1. }.into()
}

fn lightness([blue, green, red]: Pixel) -> f32 {
    0.0722 * blue + 0.7152 * green + 0.2126 * red
}

/// Blurring takes some of the colour away, and glass brings it back.
fn vivid(color: Pixel) -> Pixel {
    const VIVID: f32 = 1.35;
    let grey = color.iter().sum::<f32>() / 3.;
    color.map(|channel| (grey + (channel - grey) * VIVID).clamp(0., 255.))
}

/// The colour at a place between the pixels.
fn between(pixels: &[Pixel], (width, height): (usize, usize), left: f32, top: f32) -> Pixel {
    let at = |x: usize, y: usize| pixels[y.min(height - 1) * width + x.min(width - 1)];
    let (column, row) = (left as usize, top as usize);
    let (across, down) = (left.fract(), top.fract());
    let (a, b, c, d) = (at(column, row), at(column + 1, row), at(column, row + 1), at(column + 1, row + 1));
    std::array::from_fn(|i| {
        let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
        mix(mix(a[i], b[i], across), mix(c[i], d[i], across), down)
    })
}

/// A darker color of the picture itself, because black looks like smoke in front of a bright sky. It covers as much as
/// the brightest places need, such as sky between leaves, because words are lost there first.
fn shade(pixels: &[Pixel], (width, height): (usize, usize), lie: Lie) -> Hsla {
    const DARK_ENOUGH: f32 = 0.44;
    const DARK: f32 = 0.17;
    let rows = ((height as f32 * TITLE_BAR / lie.height).ceil() as usize).clamp(1, height);
    let top = &pixels[..rows * width];
    let mut lights: Vec<f32> = top.iter().map(|pixel| lightness(*pixel) / 255.).collect();
    let most = lights.len() * 9 / 10;
    let bright = *lights.select_nth_unstable_by(most, f32::total_cmp).1;
    let color = vivid(vivid(average(top)));
    let darker = (DARK * 255. / lightness(color).max(1.)).min(1.);
    let covers = (bright - DARK_ENOUGH) / (bright - DARK).max(0.01);
    solid(color.map(|part| part * darker)).opacity(covers.clamp(0.14, 1.))
}

/// Pictures hold blue, green, red and opacity.
fn shrink(picture: &RenderImage, lie: Lie, to: (usize, usize)) -> Vec<Pixel> {
    let size = picture.size(0);
    let (wide, high) = (size.width.0 as f32, size.height.0 as f32);
    let Some(bytes) = picture.as_bytes(0).filter(|_| wide > 0. && high > 0.) else {
        return vec![[0.; 3]; to.0 * to.1];
    };
    let Cover { zoom, left, top } = lie.cover((wide, high));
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
                let column = ((left + across) / zoom).clamp(0., wide - 1.) as usize;
                let row = ((top + down) / zoom).clamp(0., high - 1.) as usize;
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

fn enlarge(pixels: &[Pixel], from: (usize, usize), to: (usize, usize)) -> RenderImage {
    let picture = image::RgbaImage::from_fn(to.0 as u32, to.1 as u32, |x, y| {
        let place = |i: u32, to: usize, from: usize| ((i as f32 + 0.5) * from as f32 / to as f32 - 0.5).max(0.);
        let color = vivid(between(pixels, from, place(x, to.0, from.0), place(y, to.1, from.1)));
        // Without a little noise, such soft colours show bands.
        let noise = random(y * to.0 as u32 + x, 7) as f32 - 0.5;
        let [blue, green, red] = color.map(|channel| (channel + noise).round().clamp(0., 255.) as u8);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_loses_their_head_in_a_wide_window() {
        let lie = |people| Lie { width: 1000., height: 780., end: 400., melts: Some(170.), people };
        // Twice as high as there is room for.
        let top = |people| lie(people).cover((500., 400.)).top;
        assert_eq!(top(None), 200.);
        assert_eq!(top(Some(0.1)), 0.);
        assert_eq!(top(Some(0.5)), 240.);
        assert_eq!(top(Some(0.9)), 400.);
    }

    /// White words, the quieter ones too, read well on every ground there can be.
    #[test]
    fn the_ground_is_dark_enough_for_words() {
        let line = |c: f32| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
        for color in [[255.; 3], [0., 255., 255.], [255., 200., 160.], [90., 160., 220.], [128.; 3], [0.; 3]] {
            let ground = calm(color, 0.).map(|part| part / 255.);
            // The quieter words let a fifth of the ground through.
            let words = ground.map(|part| 0.8 + 0.2 * part);
            let light = |c: Pixel| lightness(c.map(line));
            let contrast = (light(words) + 0.05) / (light(ground) + 0.05);
            assert!(contrast >= 4.5, "{color:?}: {contrast}");
        }
    }

    #[test]
    fn the_title_bar_reads_well_on_every_sky() {
        let lie = Lie { width: 1000., height: 800., end: 800., melts: None, people: None };
        let line = |c: f32| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
        for sky in [[255.; 3], [235., 200., 190.], [200., 220., 255.], [128.; 3], [0.; 3]] {
            let shade = shade(&vec![sky; 160 * 128], (160, 128), lie);
            let Rgba { r, g, b, a } = shade.into();
            let seen = [b, g, r].into_iter().zip(sky).map(|(shade, sky)| line(shade * a + sky / 255. * (1. - a)));
            let [blue, green, red] = seen.collect::<Vec<_>>().try_into().unwrap();
            let contrast = 1.05 / (lightness([blue, green, red]) + 0.05);
            assert!(contrast >= 4.5, "{sky:?}: {contrast}");
        }
    }
}
