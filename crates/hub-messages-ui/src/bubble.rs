//! What messages are written on.

use gpui_kit::prelude::*;
use gpui_kit::{
    App, BorderStyle, BoxShadow, Corners, Hsla, Pixels, canvas, div, linear_color_stop, linear_gradient, px, quad, rgb,
    transparent_black,
};
use hub_ui::{ActiveStyle, Style, glow};

const ROUND: Pixels = px(20.);
/// Where a bubble touches the next one of the same person.
const NEAR: Pixels = px(6.);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Mine,
    Theirs,
    Ai,
}

/// The corners of a bubble among others by the same person.
pub fn corners(side: Side, opens: bool, closes: bool) -> Corners<Pixels> {
    let (top, bottom) = (if opens { ROUND } else { NEAR }, if closes { ROUND } else { NEAR });
    match side {
        Side::Mine => Corners { top_left: ROUND, bottom_left: ROUND, top_right: top, bottom_right: bottom },
        _ => Corners { top_right: ROUND, bottom_right: ROUND, top_left: top, bottom_left: bottom },
    }
}

/// The colours of one's own words from the top of the window to its bottom, as if a lamp stood above them.
fn lamplight(style: &Style) -> (Hsla, Hsla) {
    let (top, bottom) = if style.dark { (0xffdc9a, 0xff9f7a) } else { (0xffd685, 0xffa27c) };
    (rgb(top).into(), rgb(bottom).into())
}

pub fn on_lamplight() -> Hsla {
    rgb(0x3a1d08).into()
}

fn between(from: Hsla, to: Hsla, t: f32) -> Hsla {
    let (a, b, t) = (from.to_rgb(), to.to_rgb(), t.clamp(0., 1.));
    let mix = |a: f32, b: f32| a + (b - a) * t;
    gpui_kit::Rgba { r: mix(a.r, b.r), g: mix(a.g, b.g), b: mix(a.b, b.b), a: mix(a.a, b.a) }.into()
}

/// The background of a message. Goes into a `relative` element, first. `lit` lights it up for a moment, for a message
/// somebody was led to.
pub fn background(side: Side, corners: Corners<Pixels>, lit: f32, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let c = &style.colors;
            let none = transparent_black();
            let shadow = |color: Hsla, y: f32, blur: f32| BoxShadow::new(px(0.), px(y), color).blur_radius(px(blur));
            if lit > 0. {
                window.paint_drop_shadows(bounds, corners, &[shadow(c.accent.opacity(0.7 * lit), 0., 26.)]);
            }
            match side {
                Side::Mine => {
                    let (top, bottom) = lamplight(&style);
                    let height = window.viewport_size().height;
                    let at = |y: Pixels| between(top, bottom, y / height);
                    let (from, to) = (at(bounds.top()), at(bounds.bottom()));
                    let strength = if style.dark { 0.16 } else { 0.30 };
                    window.paint_drop_shadows(bounds, corners, &[shadow(to.opacity(strength), 5., 16.)]);
                    let fill = linear_gradient(180., linear_color_stop(from, 0.), linear_color_stop(to, 1.));
                    window.paint_quad(quad(bounds, corners, fill, px(0.), none, BorderStyle::Solid));
                    let edge = BoxShadow::new(px(0.), px(1.), gpui_kit::white().opacity(0.45)).inset();
                    window.paint_inset_shadows(bounds, corners, &[edge]);
                }
                Side::Theirs => {
                    let fill = if style.dark { rgb(0x39417a) } else { rgb(0xffffff) };
                    let fill = Hsla::from(fill).opacity(if style.dark { 0.62 } else { 0.86 });
                    window.paint_drop_shadows(bounds, corners, &[shadow(c.card_shadow.opacity(0.22), 4., 14.)]);
                    window.paint_quad(quad(bounds, corners, fill, px(1.), c.card_border, BorderStyle::Solid));
                }
                Side::Ai => {
                    let (from, to) = if style.dark { (0.26, 0.15) } else { (0.17, 0.20) };
                    let base = Hsla::from(if style.dark { rgb(0x2c2f62) } else { rgb(0xffffff) });
                    let base = base.opacity(if style.dark { 0.6 } else { 0.82 });
                    window.paint_drop_shadows(bounds, corners, &[shadow(glow::violet().opacity(0.14), 5., 18.)]);
                    window.paint_quad(quad(bounds, corners, base, px(0.), none, BorderStyle::Solid));
                    let fill = linear_gradient(
                        120.,
                        linear_color_stop(glow::violet().opacity(from), 0.),
                        linear_color_stop(glow::amber().opacity(to), 1.),
                    );
                    let border = glow::violet().opacity(if style.dark { 0.34 } else { 0.24 });
                    window.paint_quad(quad(bounds, corners, fill, px(1.), border, BorderStyle::Solid));
                }
            }
        },
    )
    .absolute()
    .inset_0()
}

/// Three dots that rise one after the other, for somebody who is writing. `time` is in seconds.
pub fn dots(color: Hsla, time: f32) -> impl IntoElement {
    div().flex().items_center().gap(px(5.)).h(px(20.)).children((0..3).map(move |index| {
        let phase = (time * 1.25 - index as f32 * 0.16).rem_euclid(1.);
        // Up and down in the first half, then a rest.
        let up = if phase < 0.5 { (phase * 2. * std::f32::consts::PI).sin() } else { 0. };
        div().relative().top(px(-4. * up)).size(px(7.)).rounded_full().bg(color.opacity(0.45 + 0.5 * up))
    }))
}
