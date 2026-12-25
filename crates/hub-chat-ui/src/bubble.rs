//! What messages are written on.

use gpui_kit::prelude::*;
use gpui_kit::{App, BorderStyle, BoxShadow, Corners, Hsla, Pixels, canvas, div, px, quad, transparent_black};
use hub_ui::{ActiveStyle, Style, high};

/// As wide as a chat gets, however wide the window is.
pub const WIDTH: f32 = 880.;
/// How much of its color text keeps that matters less, on whatever a message is written on.
pub const QUIET: f32 = 0.85;
/// The room beside the words of a message.
pub const BESIDE: Pixels = px(16.);

const ROUND: Pixels = px(14.);
/// Where a bubble touches the next one of the same person.
const NEAR: Pixels = px(4.);

/// As wide as one message gets: a line that is good to read, and the room around it.
pub fn widest(style: &Style) -> Pixels {
    style.metrics.measure + BESIDE * 2.
}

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
                    window.paint_quad(quad(bounds, corners, c.said, px(0.), none, BorderStyle::Solid));
                }
                Side::Theirs => {
                    window.paint_quad(quad(bounds, corners, c.subtle_hover, px(0.), none, BorderStyle::Solid));
                }
                Side::Ai => {
                    window.paint_quad(quad(bounds, corners, c.card, px(1.), c.card_border, BorderStyle::Solid));
                }
            }
        },
    )
    .absolute()
    .inset_0()
}

/// Three dots that rise one after the other, for somebody who is writing. `time` is in seconds.
pub fn dots(color: Hsla, time: f32) -> impl IntoElement {
    div().flex().items_center().gap(px(5.)).h(high(20.)).children((0..3).map(move |index| {
        let phase = (time * 1.25 - index as f32 * 0.16).rem_euclid(1.);
        // Up and down in the first half, then a rest.
        let up = if phase < 0.5 { (phase * 2. * std::f32::consts::PI).sin() } else { 0. };
        div().relative().top(px(-4. * up)).size(px(7.)).rounded_full().bg(color.opacity(0.45 + 0.5 * up))
    }))
}
