//! Snow and rain that keep falling, for as long as somebody is looking.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{Animation, AnimationExt, AnyElement, Bounds, Point, Window, canvas, fill, px, size, white};

use super::{
    scene::random,
    sky::{Sky, smooth},
    weather::Weather,
};

/// After this time every flake and every drop has come back to where it started.
const LOOP: Duration = Duration::from_secs(120);
/// Every second picture of an ordinary screen, which is 30. The next one has to be asked for well before it is due, or it
/// comes too late and only every third is drawn.
const FRAMES_PER_SECOND: f32 = 45.;
/// How heavily it snows when the app only knows that it is a cold winter.
const SOME: f32 = 0.5;

/// What comes from the sky. It stands still when `moving` is false.
pub fn falling(sky: &Sky, moving: bool) -> Vec<AnyElement> {
    let (rain, snow) = match sky.weather {
        Some(Weather { rain, snow, .. }) => (rain as f32, snow as f32),
        None => (0., if sky.climate.snow { SOME } else { 0. }),
    };
    // Rain is made of light, and there is less of it at night.
    let light = 1. - 0.45 * smooth(sky.darkness()) as f32;
    let snow = (snow > 0.).then(|| layer("snow", moving, move |t, bounds, window| paint_snow(snow, t, bounds, window)));
    let rain =
        (rain > 0.).then(|| layer("rain", moving, move |t, bounds, window| paint_rain(rain, light, t, bounds, window)));
    snow.into_iter().chain(rain).collect()
}

fn layer(
    id: &'static str,
    moving: bool,
    paint: impl Fn(f32, Bounds<gpui_kit::Pixels>, &mut Window) + Clone + 'static,
) -> AnyElement {
    let at = move |t: f32| {
        let paint = paint.clone();
        canvas(|_, _, _| {}, move |bounds, (), window, _| paint(t, bounds, window)).size_full()
    };
    let layer = gpui_kit::div().absolute().inset_0();
    if !moving {
        return layer.child(at(0.)).into_any_element();
    }
    let animation = Animation::new(LOOP).repeat_synced().with_max_fps(FRAMES_PER_SECOND);
    layer.with_animation(id, animation, move |layer, t| layer.child(at(t))).into_any_element()
}

/// Words are on the left, and nothing should get in between the letters.
fn calm(x: f32, width: f32) -> f32 {
    (x / (width * 0.6)).clamp(0.3, 1.)
}

fn paint_snow(heavy: f32, t: f32, bounds: Bounds<gpui_kit::Pixels>, window: &mut Window) {
    let (width, height) = (bounds.size.width.as_f32(), bounds.size.height.as_f32());
    let count = (width * height / 4500. * heavy) as u32;
    for i in 0..count {
        let random = |salt| random(i, salt) as f32;
        // What is close is large, and seems to fall faster.
        let close = random(43).powi(2);
        let falls = 3. + (close * 4.).round();
        let sways = 2. + (random(45) * 5.).round();
        let sway = (t * sways * std::f32::consts::TAU + random(46) * 6.).sin() * (5. + 9. * close);
        let x = random(41) * (width + 40.) - 20. + sway;
        let y = (random(42) + t * falls).fract() * (height + 20.) - 10.;
        let flake = px(1.4 + 2.8 * close);
        let place = Bounds { origin: bounds.origin + Point::new(px(x), px(y)), size: size(flake, flake) };
        let quad = fill(place, white().opacity((0.25 + 0.5 * random(44)) * calm(x, width)));
        window.paint_quad(quad.corner_radii(flake / 2.));
    }
}

fn paint_rain(heavy: f32, light: f32, t: f32, bounds: Bounds<gpui_kit::Pixels>, window: &mut Window) {
    let (width, height) = (bounds.size.width.as_f32(), bounds.size.height.as_f32());
    let count = (width * height / 3600. * heavy) as u32;
    for i in 0..count {
        let random = |salt| random(i, salt) as f32;
        let close = random(53).powi(2);
        // Between a second and two for the whole way down.
        let falls = 62. + (close * 48.).round();
        let x = random(51) * width;
        let long = 9. + 17. * close;
        let y = (random(52) + t * falls).fract() * (height + 2. * long) - long;
        let drop = size(px(0.8 + 0.7 * close), px(long));
        let place = Bounds { origin: bounds.origin + Point::new(px(x), px(y)), size: drop };
        let quad = fill(place, white().opacity((0.16 + 0.26 * random(54)) * light * calm(x, width)));
        window.paint_quad(quad.corner_radii(drop.width / 2.));
    }
}
