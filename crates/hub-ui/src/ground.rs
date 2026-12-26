//! What windows are made of where the system shows nothing through them, see `window_glass.rs` for all others: thick
//! glass in front of the scene of the theme. Its light comes through so softly that
//! nothing can be made out, and calm enough for long texts. The scene fills the screen and not the window, so a window
//! that is moved shows another part of it, as if it was really there.
//!
//! Nothing moves there, so it is a picture that is worked out once for each theme.

use std::{collections::HashMap, sync::Arc};

use gpui_kit::prelude::*;
use gpui_kit::{App, Bounds, Corners, Global, Hsla, Pixels, RenderImage, Task, Window, WindowId, canvas, fill};
use hub_scenes::small;
use hub_themes::Theme;
use image::{Frame, RgbaImage, imageops::thumbnail};

use crate::{
    ActiveStyle, Coming, Style,
    window_glass::{paint_window, seen_through},
};

/// Paints what a window is made of. Every window has it once, as the first thing in it, and everything else lies on it.
/// It can't hide anything, because on most systems one sees through it.
pub fn ground() -> impl IntoElement {
    ground_for(|_| false)
}

/// The same for a window that can have a picture in it, which has white words on it by day as well. The glass that goes
/// on from there has to be dark, too, for as long as `by_night` says so.
pub fn ground_for(by_night: impl Fn(&App) -> bool + 'static) -> impl IntoElement {
    let paint = move |bounds, (), window: &mut Window, cx: &mut App| match seen_through(cx) {
        Some(much) => paint_window(much, by_night(cx), bounds, window, cx),
        None => paint(bounds, Corners::default(), window, cx),
    };
    canvas(|_, _, _| {}, paint).absolute().inset_0()
}

/// The ground without anything to see through it, for what stands beyond its window or in front of everything.
pub(crate) fn paint(bounds: Bounds<Pixels>, corners: Corners<Pixels>, window: &mut Window, cx: &mut App) {
    let style = cx.style();
    let Some(picture) = Grounds::of(&style, cx) else {
        return window.paint_quad(fill(bounds, style.ground()).corner_radii(corners));
    };
    let whole = screen(window, cx);
    if let Err(error) = window.paint_image(bounds, whole, corners, picture, 0, false) {
        tracing::warn!(%error, "the ground of a window could not be painted");
    }
}

/// Where the screen is, as seen from the upper left corner of the window.
fn screen(window: &Window, cx: &mut App) -> Bounds<Pixels> {
    let (id, place) = (window.window_handle().window_id(), window.bounds());
    if let Some((before, screen)) = cx.default_global::<Grounds>().screens.get(&id)
        && *before == place
    {
        return *screen;
    }
    let screen = window.display(cx).map_or(place, |display| display.bounds());
    // A window can stand out over the edge of its screen.
    let whole = screen.union(&place);
    let seen = Bounds { origin: whole.origin - place.origin, size: whole.size };
    cx.global_mut::<Grounds>().screens.insert(id, (place, seen));
    seen
}

/// The picture for a theme by day or by night.
#[derive(Clone, Copy, PartialEq)]
struct What {
    theme: &'static Theme,
    is_dark: bool,
    /// The theme of the system has the color that somebody chose there.
    accent: Hsla,
}

#[derive(Default)]
struct Grounds {
    /// Only the last few, because somebody may look at one theme after the other.
    made: Vec<(What, Arc<RenderImage>)>,
    making: Option<(What, Task<()>)>,
    screens: HashMap<WindowId, (Bounds<Pixels>, Bounds<Pixels>)>,
}

impl Global for Grounds {}

/// Day and night of this theme and of the one before.
const KEEPS: usize = 4;

impl Grounds {
    /// The picture for this style, or the last one there was while it is being made.
    fn of(style: &Style, cx: &mut App) -> Option<Arc<RenderImage>> {
        let what = What { theme: style.theme, is_dark: style.dark, accent: style.colors.accent };
        let grounds = cx.default_global::<Self>();
        if let Some((_, picture)) = grounds.made.iter().find(|(made, _)| *made == what) {
            return Some(picture.clone());
        }
        if grounds.making.as_ref().is_none_or(|(making, _)| *making != what) {
            let tone = style.colors.window;
            // A window that comes waits for the first one.
            let coming = grounds.made.is_empty().then(|| Coming::new(cx));
            let making = cx.background_executor().spawn(async move { make(what, tone) });
            let task = cx.spawn(async move |cx| {
                let picture = making.await;
                drop(coming);
                cx.update(|cx| {
                    let grounds = cx.global_mut::<Self>();
                    grounds.making = None;
                    grounds.made.push((what, picture));
                    let old = (grounds.made.len() > KEEPS).then(|| grounds.made.remove(0));
                    if let Some((_, picture)) = old {
                        cx.drop_image(picture, None);
                    }
                    cx.refresh_windows();
                });
            });
            cx.global_mut::<Self>().making = Some((what, task));
        }
        let same = |(made, _): &&(What, _)| made.is_dark == what.is_dark;
        cx.global::<Self>().made.iter().rev().find(same).map(|(_, picture)| picture.clone())
    }
}

/// Red, green and blue as amounts of light, which can be added up.
type Rays = [f32; 3];
/// How bright a color looks, and how far it is from grey to red or green, and to yellow or blue. That is Oklab, where
/// equal steps look equal.
type Lab = [f32; 3];

/// How large the picture is while it is blurred. Nothing finer than this is left afterwards anyway.
const COARSE: (usize, usize) = (240, 150);
const SHOWN: (u32, u32) = (960, 600);

fn make(What { theme, is_dark, accent }: What, tone: Hsla) -> Arc<RenderImage> {
    let (tone, accent) = (rays_of(tone), rays_of(accent));
    let mut rays = small(theme.id).and_then(scene).unwrap_or_else(|| glow(accent, tone, is_dark));
    // How far each pixel spreads. At night a shape is seen more easily.
    let reach = if is_dark { 15 } else { 12 };
    for _ in 0..3 {
        rays = spread(&spread(&rays, COARSE.0, 1, reach), COARSE.1, COARSE.0, reach);
    }
    let seen: Vec<Lab> = rays.iter().map(|it| lab_of(*it)).collect();
    let mut lights: Vec<f32> = seen.iter().map(|lab| lab[0]).collect();
    lights.sort_unstable_by(f32::total_cmp);
    let brightest = lights[lights.len() * 98 / 100].max(0.001);
    let calms = Calms { brightest, tone: lab_of(tone), accent: lab_of(accent), is_dark };
    let calmed: Vec<Rays> = seen.iter().map(|it| calms.calm(*it).map(screen_of)).collect();
    let picture = RgbaImage::from_fn(SHOWN.0, SHOWN.1, |x, y| {
        let at = |at: u32, shown: u32, coarse: usize| (at as f32 + 0.5) * coarse as f32 / shown as f32 - 0.5;
        let color = between(&calmed, at(x, SHOWN.0, COARSE.0), at(y, SHOWN.1, COARSE.1));
        // Less than a step of the screen up or down, or a soft color would have edges.
        let noise = grain(x, y) + grain(x + 71, y + 113) - 1.;
        let [red, green, blue] = color.map(|part| (part * 255. + noise).round().clamp(0., 255.) as u8);
        // gpui wants blue first.
        image::Rgba([blue, green, red, 255])
    });
    Arc::new(RenderImage::new(vec![Frame::new(picture)]))
}

/// The picture of a scene.
fn scene(jpeg: &[u8]) -> Option<Vec<Rays>> {
    let picture = image::load_from_memory(jpeg).ok()?.into_rgb8();
    let coarse = thumbnail(&picture, COARSE.0 as u32, COARSE.1 as u32);
    Some(coarse.pixels().map(|pixel| pixel.0.map(|part| ray_of(f32::from(part) / 255.))).collect())
}

/// Light in the color of the system, for a theme without a scene: some falls in at the top, and some lies at the bottom.
fn glow(accent: Rays, tone: Rays, is_dark: bool) -> Vec<Rays> {
    /// Where each light is, how far it reaches, how strong it is, and how far its color is from the accent.
    const LIGHTS: [([f32; 2], f32, f32, [f32; 3]); 4] = [
        ([0.12, 0.02], 0.55, 1.0, [1.0, 1.0, 1.0]),
        ([0.86, 0.12], 0.45, 0.7, [1.5, 0.75, 1.1]),
        ([0.70, 1.00], 0.60, 0.9, [0.7, 1.2, 1.1]),
        ([0.10, 0.95], 0.40, 0.4, [1.3, 0.9, 1.2]),
    ];
    let strong = if is_dark { 0.55 } else { 0.8 };
    let pixels = (0..COARSE.0 * COARSE.1).map(|at| {
        let place = [(at % COARSE.0) as f32 / COARSE.0 as f32, (at / COARSE.0) as f32 / COARSE.1 as f32];
        LIGHTS.iter().fold(tone, |under, (middle, reach, much, turned)| {
            let far = ((place[0] - middle[0]).powi(2) + (place[1] - middle[1]).powi(2)) / (reach * reach);
            let part = strong * much * (-2. * far).exp();
            std::array::from_fn(|i| under[i] + ((accent[i] * turned[i]).min(1.) - under[i]) * part)
        })
    });
    pixels.collect()
}

/// Brings a scene into the range that words need. What is dark there gets the tone of the theme, and the brighter it is,
/// the more it has the colors of the scene.
struct Calms {
    brightest: f32,
    tone: Lab,
    accent: Lab,
    is_dark: bool,
}

impl Calms {
    fn calm(&self, [light, green, blue]: Lab) -> Rays {
        let share = (light / self.brightest).clamp(0., 1.05);
        let [tone, accent] = [self.tone, self.accent].map(|[_, green, blue]| [green, blue]);
        // In the direction of the accent, and this far at most.
        let toward = |most: f32| {
            let far = accent[0].hypot(accent[1]);
            accent.map(|part| part / far.max(0.0001) * far.min(most))
        };
        let (light, breath, seen, most) = match self.is_dark {
            true => {
                let own = toward(0.02);
                let seen = [green, blue].map(|part| part * 0.5);
                (0.19 + 0.112 * share.powf(1.4), toward(0.032), [seen[0] + own[0], seen[1] + own[1]], 0.062)
            }
            false => (0.925 + 0.06 * share, toward(0.019), [green, blue].map(|part| part * 0.75), 0.06),
        };
        let mixed: [f32; 2] = std::array::from_fn(|i| {
            let dark = tone[i] + breath[i];
            dark + (seen[i] + tone[i] * 0.3 - dark) * share.min(1.)
        });
        // Strong colors come closer to the strongest there may be, and never quite reach it.
        let far = mixed[0].hypot(mixed[1]).max(0.0001);
        let keeps = most * (far / most).tanh() / far;
        within(rays_of_lab([light, mixed[0] * keeps, mixed[1] * keeps]))
    }
}

/// What a screen can't show gives up some of its color, and stays as bright.
fn within(rays: Rays) -> Rays {
    let light = light_of(&rays);
    let (least, most) = rays.iter().fold((0_f32, 1_f32), |(least, most), part| (least.min(*part), most.max(*part)));
    let above = if most > 1. { (1. - light) / (most - light) } else { 1. };
    let below = if least < 0. { light / (light - least) } else { 1. };
    rays.map(|part| light + (part - light) * above.min(below))
}

/// The average of everything within reach, `step` apart in rows of this length.
fn spread(pixels: &[Rays], long: usize, step: usize, reach: isize) -> Vec<Rays> {
    let across = pixels.len() / long;
    let mut result = vec![[0.; 3]; pixels.len()];
    for row in 0..across {
        let first = if step == 1 { row * long } else { row };
        let at = |i: isize| pixels[first + i.clamp(0, long as isize - 1) as usize * step];
        let mut sum = (-reach..=reach).fold([0.; 3], |sum: Rays, i| std::array::from_fn(|c| sum[c] + at(i)[c]));
        for i in 0..long as isize {
            result[first + i as usize * step] = sum.map(|sum| sum / (2 * reach + 1) as f32);
            let (comes, goes) = (at(i + reach + 1), at(i - reach));
            sum = std::array::from_fn(|c| sum[c] + comes[c] - goes[c]);
        }
    }
    result
}

/// The color at a place between the pixels, without an edge where the next one begins.
fn between(pixels: &[Rays], left: f32, top: f32) -> Rays {
    let (width, height) = COARSE;
    let at = |x: isize, y: isize| {
        pixels[y.clamp(0, height as isize - 1) as usize * width + x.clamp(0, width as isize - 1) as usize]
    };
    // A cubic B-spline.
    let parts = |t: f32| {
        let s = 1. - t;
        [s * s * s, 3. * t * t * t - 6. * t * t + 4., 3. * s * s * s - 6. * s * s + 4., t * t * t].map(|part| part / 6.)
    };
    let (column, row) = (left.floor(), top.floor());
    let (across, down) = (parts(left - column), parts(top - row));
    let mut sum = [0.; 3];
    for (j, down) in down.iter().enumerate() {
        for (i, across) in across.iter().enumerate() {
            let pixel = at(column as isize + i as isize - 1, row as isize + j as isize - 1);
            sum = std::array::from_fn(|c| sum[c] + pixel[c] * across * down);
        }
    }
    sum
}

/// From 0 to 1, different for every pixel.
fn grain(x: u32, y: u32) -> f32 {
    let mut mixed = x.wrapping_mul(0x9e37_79b1) ^ y.wrapping_mul(0x85eb_ca77);
    mixed = (mixed ^ (mixed >> 15)).wrapping_mul(0xc2b2_ae3d);
    ((mixed ^ (mixed >> 13)) & 0xffff) as f32 / 65535.
}

fn light_of(rays: &Rays) -> f32 {
    0.2126 * rays[0] + 0.7152 * rays[1] + 0.0722 * rays[2]
}

fn lab_of([red, green, blue]: Rays) -> Lab {
    let long = (0.412_221_46 * red + 0.536_332_55 * green + 0.051_445_995 * blue).cbrt();
    let middle = (0.211_903_5 * red + 0.680_699_5 * green + 0.107_396_96 * blue).cbrt();
    let short = (0.088_302_46 * red + 0.281_718_85 * green + 0.629_978_7 * blue).cbrt();
    [
        0.210_454_26 * long + 0.793_617_8 * middle - 0.004_072_047 * short,
        1.977_998_5 * long - 2.428_592_2 * middle + 0.450_593_7 * short,
        0.025_904_037 * long + 0.782_771_77 * middle - 0.808_675_77 * short,
    ]
}

fn rays_of_lab([light, green, blue]: Lab) -> Rays {
    let long = (light + 0.396_337_78 * green + 0.215_803_76 * blue).powi(3);
    let middle = (light - 0.105_561_346 * green - 0.063_854_17 * blue).powi(3);
    let short = (light - 0.089_484_18 * green - 1.291_485_5 * blue).powi(3);
    [
        4.076_741_7 * long - 3.307_711_6 * middle + 0.230_969_94 * short,
        -1.268_438 * long + 2.609_757_4 * middle - 0.341_319_38 * short,
        -0.004_196_086_3 * long - 0.703_418_6 * middle + 1.707_614_7 * short,
    ]
}

fn ray_of(part: f32) -> f32 {
    if part <= 0.04045 { part / 12.92 } else { ((part + 0.055) / 1.055).powf(2.4) }
}

fn screen_of(ray: f32) -> f32 {
    if ray <= 0.0031308 { ray * 12.92 } else { 1.055 * ray.powf(1. / 2.4) - 0.055 }
}

fn rays_of(color: Hsla) -> Rays {
    let color = color.to_rgb();
    [color.r, color.g, color.b].map(ray_of)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colors::{GROUND_BY_DAY, GROUND_BY_NIGHT, rgb};

    /// Words are checked against the brightest ground at night and the darkest by day, see `colors.rs`.
    #[test]
    fn the_ground_is_as_calm_as_words_need_it() {
        for theme in hub_themes::themes() {
            for is_dark in [false, true] {
                let tone = theme.tones.map_or(0x808080, |tones| if is_dark { tones.night.0 } else { tones.day.0 });
                let picture = make(What { theme, is_dark, accent: rgb(0xffb900) }, rgb(tone));
                let lights =
                    picture.as_bytes(0).unwrap().chunks_exact(4).map(|pixel| {
                        light_of(&[pixel[2], pixel[1], pixel[0]].map(|part| ray_of(f32::from(part) / 255.)))
                    });
                let (least, most) = lights.fold((1_f32, 0_f32), |(least, most), it| (least.min(it), most.max(it)));
                match is_dark {
                    true => assert!(most <= GROUND_BY_NIGHT + 0.004, "{} at night: {most}", theme.id),
                    false => assert!(least >= GROUND_BY_DAY - 0.015, "{} by day: {least}", theme.id),
                }
                // Something of the scene is left.
                assert!(most > least * 1.02, "{}: {least} to {most}", theme.id);
            }
        }
    }
}
