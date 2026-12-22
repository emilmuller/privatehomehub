use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{Animation, AnimationExt, Bounds, Point, canvas, fill, px, size, white};

use super::scene::random;

/// After this time every flake has come back to where it started.
const LOOP: Duration = Duration::from_secs(120);
/// Snow is slow. More than this nobody sees.
const FRAMES_PER_SECOND: f32 = 30.;

/// Snow that keeps falling, for as long as somebody is looking.
pub fn snowfall(falling: bool) -> impl IntoElement {
    let flakes = move |t: f32| {
        canvas(
            |_, _, _| {},
            move |bounds, (), window, _| {
                let (width, height) = (bounds.size.width.as_f32(), bounds.size.height.as_f32());
                let count = (width * height / 9000.) as u32;
                for i in 0..count {
                    let random = |salt| random(i, salt) as f32;
                    // What is close is large, and seems to fall faster.
                    let close = random(43).powi(2);
                    let falls = 3. + (close * 4.).round();
                    let sways = 2. + (random(45) * 5.).round();
                    let sway = (t * sways * std::f32::consts::TAU + random(46) * 6.).sin() * (5. + 9. * close);
                    let x = random(41) * (width + 40.) - 20. + sway;
                    let y = (random(42) + t * falls).fract() * (height + 20.) - 10.;
                    // Words are on the left, and snow should not get in between the letters.
                    let calm = (x / (width * 0.6)).clamp(0.3, 1.);
                    let flake = px(1.4 + 2.8 * close);
                    let place = Bounds { origin: bounds.origin + Point::new(px(x), px(y)), size: size(flake, flake) };
                    let quad = fill(place, white().opacity((0.25 + 0.5 * random(44)) * calm));
                    window.paint_quad(quad.corner_radii(flake / 2.));
                }
            },
        )
        .size_full()
    };
    let sky = gpui_kit::div().absolute().inset_0();
    if !falling {
        return sky.child(flakes(0.)).into_any_element();
    }
    let animation = Animation::new(LOOP).repeat_synced().with_max_fps(FRAMES_PER_SECOND);
    sky.with_animation("snowfall", animation, move |sky, t| sky.child(flakes(t))).into_any_element()
}
