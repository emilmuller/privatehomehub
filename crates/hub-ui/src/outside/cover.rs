//! How a photo lies in a window, and what makes words easy to read that lie right on it, such as those in the title bar.

use std::ops::Range;

use gpui_kit::{Bounds, Hsla, Pixels, RenderImage, Rgba, point, px, size};

/// Blue, green and red, from 0 to 255, as pictures hold them.
type Pixel = [f32; 3];

/// A photo fills the window, whatever shape both have.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lie {
    pub width: f32,
    pub height: f32,
    /// How far down in the picture the people are, from 0 to 1.
    pub people: Option<f32>,
}

/// How large a picture is then, and what sticks out at the left and at the top.
pub struct Cover {
    pub zoom: f32,
    pub left: f32,
    pub top: f32,
}

impl Lie {
    /// Shows the middle of the picture. If there are people in it, it shows them, so that nobody loses their head in a
    /// wide window.
    pub fn cover(&self, (wide, high): (f32, f32)) -> Cover {
        /// People look best a little above the middle.
        const PEOPLE: f32 = 0.4;
        let zoom = (self.width / wide).max(self.height / high);
        let (out, over) = (wide * zoom - self.width, high * zoom - self.height);
        let top = match self.people {
            Some(people) => (people * high * zoom - PEOPLE * self.height).clamp(0., over.max(0.)),
            None => over / 2.,
        };
        Cover { zoom, left: out / 2., top }
    }
}

/// How far down the words in the title bar reach.
pub const TITLE_BAR: Pixels = px(40.);

/// What these lines of words need that lie on the picture. It is a darker color of the picture itself, because black looks
/// like smoke in front of a bright sky.
pub fn shade(picture: &RenderImage, lie: Lie, lines: &[Range<Pixels>]) -> Hsla {
    /// About as wide as a word with some room around it. Words are lost in the brightest place first, which can be a small
    /// one, such as snow on a hill at night.
    const WORD: f32 = 110.;
    let places = lines.iter().flat_map(|line| {
        // What is in the title bar is read as one line, wherever it is.
        let count = if line.start == px(0.) { 1. } else { (lie.width / WORD).ceil() };
        let place = size(px(lie.width / count), line.end.min(px(lie.height)) - line.start);
        (0..count as usize).map(move |at| Bounds::new(point(place.width * at as f32, line.start), place))
    });
    let behind: Vec<_> = places.map(|words| behind(picture, lie, words)).collect();
    shade_over(&behind)
}

/// It covers as much as the brightest of these places needs.
fn shade_over(places: &[Vec<Pixel>]) -> Hsla {
    const DARK_ENOUGH: f32 = 0.44;
    const DARK: f32 = 0.17;
    // Such as sky between leaves, but not a single star.
    let brightest = places.iter().map(|place| {
        let mut lights: Vec<f32> = place.iter().map(|pixel| lightness(*pixel) / 255.).collect();
        let most = lights.len() * 9 / 10;
        *lights.select_nth_unstable_by(most, f32::total_cmp).1
    });
    let bright = brightest.fold(0., f32::max);
    let color = vivid(average(&places.concat()));
    let darker = (DARK * 255. / lightness(color).max(1.)).min(1.);
    let covers = (bright - DARK_ENOUGH) / (bright - DARK).max(0.01);
    solid(color.map(|part| part * darker)).opacity(covers.clamp(0.14, 1.))
}

/// What of the picture lies behind these words, small.
fn behind(picture: &RenderImage, lie: Lie, words: Bounds<Pixels>) -> Vec<Pixel> {
    let (left_of_words, above_words) = (words.origin.x.as_f32(), words.origin.y.as_f32());
    let (width, height) = (words.size.width.as_f32(), words.size.height.as_f32());
    let (columns, rows) = ((width / 6.).clamp(8., 160.) as usize, (height / 5.).clamp(3., 8.) as usize);
    /// Each of them is the average of a few places, so that a single bright leaf doesn't count for all around it.
    const PLACES: usize = 4;
    let size = picture.size(0);
    let (wide, high) = (size.width.0 as f32, size.height.0 as f32);
    let Some(bytes) = picture.as_bytes(0).filter(|_| wide > 0. && high > 0.) else { return vec![[0.; 3]] };
    let Cover { zoom, left, top } = lie.cover((wide, high));
    let pixel = |at: usize| {
        let mut sum = [0.; 3];
        for i in 0..PLACES * PLACES {
            let part = |at: usize, step: usize, whole: usize, length: f32| {
                (at as f32 + (step as f32 + 0.5) / PLACES as f32) / whole as f32 * length
            };
            let across = left_of_words + part(at % columns, i % PLACES, columns, width);
            let down = above_words + part(at / columns, i / PLACES, rows, height);
            let column = ((left + across) / zoom).clamp(0., wide - 1.) as usize;
            let row = ((top + down) / zoom).clamp(0., high - 1.) as usize;
            let at = (row * wide as usize + column) * 4;
            sum.iter_mut().zip(&bytes[at..]).for_each(|(sum, byte)| *sum += f32::from(*byte));
        }
        sum.map(|sum| sum / (PLACES * PLACES) as f32)
    };
    (0..columns * rows).map(pixel).collect()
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

/// An average is greyer than what it is made of.
fn vivid(color: Pixel) -> Pixel {
    const VIVID: f32 = 1.8;
    let grey = color.iter().sum::<f32>() / 3.;
    color.map(|channel| (grey + (channel - grey) * VIVID).clamp(0., 255.))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_loses_their_head_in_a_wide_window() {
        // Twice as high as there is room for.
        let top = |people| Lie { width: 1000., height: 400., people }.cover((500., 400.)).top;
        assert_eq!(top(None), 200.);
        assert_eq!(top(Some(0.1)), 0.);
        assert_eq!(top(Some(0.5)), 240.);
        assert_eq!(top(Some(0.9)), 400.);
    }

    #[test]
    fn words_read_well_on_every_sky() {
        let line = |c: f32| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
        for sky in [[255.; 3], [235., 200., 190.], [200., 220., 255.], [128.; 3], [0.; 3]] {
            let shade = shade_over(&[vec![sky; 160]]);
            let Rgba { r, g, b, a } = shade.into();
            let seen = [b, g, r].into_iter().zip(sky).map(|(shade, sky)| line(shade * a + sky / 255. * (1. - a)));
            let [blue, green, red] = seen.collect::<Vec<_>>().try_into().unwrap();
            let contrast = 1.05 / (lightness([blue, green, red]) + 0.05);
            assert!(contrast >= 4.5, "{sky:?}: {contrast}");
        }
    }
}
