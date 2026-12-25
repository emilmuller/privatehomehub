//! What windows are made of: thick glass in front of the scene of the theme. Its light comes through so softly that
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
    ActiveStyle, Style,
    colors::{GROUND_BY_DAY, GROUND_BY_NIGHT},
};

/// Paints the ground of a window where it is put in, which has to be `relative`. It hides what is behind it, for
/// something that lies on a page and looks like one.
pub fn ground() -> impl IntoElement {
    canvas(|_, _, _| {}, |bounds, (), window, cx| paint(bounds, window, cx)).absolute().inset_0()
}

fn paint(bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let style = cx.style();
    let Some(picture) = Grounds::of(&style, cx) else { return window.paint_quad(fill(bounds, style.ground())) };
    let whole = screen(window, cx);
    if let Err(error) = window.paint_image(bounds, whole, Corners::default(), picture, 0, false) {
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
            let making = cx.background_executor().spawn(async move { make(what, tone) });
            let task = cx.spawn(async move |cx| {
                let picture = making.await;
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

/// How large the picture is while it is blurred. Nothing finer than this is left afterwards anyway.
const COARSE: (usize, usize) = (240, 150);
const SHOWN: (u32, u32) = (960, 600);
/// How far each pixel spreads while it is blurred, three times in a row.
const REACH: usize = 7;

fn make(What { theme, is_dark, accent }: What, tone: Hsla) -> Arc<RenderImage> {
    let mut rays = small(theme.id).and_then(scene).unwrap_or_else(|| glow(rays_of(accent), rays_of(tone), is_dark));
    for _ in 0..3 {
        rays = spread(&spread(&rays, COARSE.0, 1), COARSE.1, COARSE.0);
    }
    let middle = rays.iter().map(light_of).sum::<f32>() / rays.len() as f32;
    let tone = rays_of(tone);
    let calmed: Vec<Rays> = rays.iter().map(|it| calm(*it, middle, tone, is_dark).map(screen_of)).collect();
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

/// Brings the light into the range that words need, with the colors of the picture and a little of the tone of the theme.
fn calm(color: Rays, middle: f32, tone: Rays, is_dark: bool) -> Rays {
    const VIVID: f32 = 1.55;
    const TONED: f32 = 0.3;
    let light = light_of(&color);
    // Compared to the rest of the picture, so that a dark scene and a bright one both make a calm ground.
    let share = light / (light + middle.max(0.001));
    let wanted = match is_dark {
        true => GROUND_BY_NIGHT * (0.12 + 0.88 * share),
        false => GROUND_BY_DAY + (1. - GROUND_BY_DAY) * (0.1 + 0.85 * share),
    };
    let vivid: Rays = color.map(|part| (light + (part - light) * VIVID).max(0.) / light.max(0.0001));
    let toned = tone.map(|part| part / light_of(&tone).max(0.0001));
    let mixed: Rays = std::array::from_fn(|i| wanted * (vivid[i] + (toned[i] - vivid[i]) * TONED));
    // What is brighter than white gives up some of its color, and stays as bright.
    let (now, most) = (light_of(&mixed), mixed.iter().copied().fold(0., f32::max));
    let keeps = if most > 1. { (1. - now) / (most - now) } else { 1. };
    mixed.map(|part| now + (part - now) * keeps)
}

/// The average of everything within reach, `step` apart in rows of this length.
fn spread(pixels: &[Rays], long: usize, step: usize) -> Vec<Rays> {
    let across = pixels.len() / long;
    let mut result = vec![[0.; 3]; pixels.len()];
    for row in 0..across {
        let first = if step == 1 { row * long } else { row };
        let at = |i: isize| pixels[first + i.clamp(0, long as isize - 1) as usize * step];
        let reach = REACH as isize;
        let mut sum = (-reach..=reach).fold([0.; 3], |sum: Rays, i| std::array::from_fn(|c| sum[c] + at(i)[c]));
        for i in 0..long as isize {
            result[first + i as usize * step] = sum.map(|sum| sum / (2 * REACH + 1) as f32);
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
    use crate::colors::rgb;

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
