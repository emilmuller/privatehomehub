//! What messages are written on.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{
    App, BorderStyle, Bounds, BoxShadow, Corners, Hsla, LinearColorStop, Pixels, TimedTransformation, Transformation,
    Window, canvas, div, linear_color_stop, linear_gradient, px, quad, radians, svg, transparent_black,
};
use hub_ui::{
    ActiveStyle, Style, high,
    motion::{Appears, moves_in_lists},
};

/// As wide as a chat gets, however wide the window is.
pub const WIDTH: f32 = 880.;
/// The room beside the words of a message.
pub const BESIDE: Pixels = px(16.);

const ROUND: Pixels = px(14.);
/// Where a bubble touches the next one of the same person.
const NEAR: Pixels = px(4.);

/// As wide as one message gets: a line that is good to read, and the room around it.
pub fn widest(style: &Style) -> Pixels {
    style.metrics.measure + BESIDE * 2.
}

/// On a page that is narrower than this, only the button for the menu is beside a bubble.
pub const ROOM_FOR_TOOLS: Pixels = px(560.);

/// Where the words in a bubble wrap, on a page that is this wide. Something is always left beside it: a face, the tools,
/// and enough to see at a glance who wrote it.
pub fn room_for_words(page: Pixels, style: &Style) -> Pixels {
    let beside = if page < ROOM_FOR_TOOLS { px(165.) } else { px(230.) };
    (page - beside).clamp(px(140.), style.metrics.measure)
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

/// The background of a message. Goes into a `relative` element, first, and what the message says is drawn `in_message`. `lit` lights it up for a moment, for a message
/// somebody was led to.
pub fn background(side: Side, corners: Corners<Pixels>, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let c = &style.colors;
            let none = transparent_black();
            match side {
                Side::Mine => {
                    let whole = window.viewport_size().height;
                    let color = |at: Pixels| linear_color_stop(said_at(c.said, c.on_said, at / whole), 0.);
                    let (top, bottom) =
                        (color(bounds.top()), LinearColorStop { percentage: 1., ..color(bounds.bottom()) });
                    let color = linear_gradient(180., top, bottom);
                    window.paint_quad(quad(bounds, corners, color, px(0.), none, BorderStyle::Solid));
                }
                Side::Theirs => {
                    window.paint_quad(quad(bounds, corners, c.subtle_hover, px(0.), none, BorderStyle::Solid));
                }
                Side::Ai => {
                    window.paint_quad(quad(bounds, corners, c.card, px(0.), none, BorderStyle::Solid));
                }
            }
        },
    )
    .absolute()
    .inset_0()
}

/// The light around a bubble that somebody was led to. It goes behind that.
pub fn light(corners: Corners<Pixels>, cx: &App) -> impl IntoElement + use<> {
    let color = cx.style().colors.accent.opacity(0.7);
    let paint = move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
        window.paint_drop_shadows(bounds, corners, &[BoxShadow::new(px(0.), px(0.), color).blur_radius(px(26.))]);
    };
    canvas(|_, _, _| {}, paint).absolute().inset_0().shines("light", cx)
}

/// The color of one's own messages at some height of the window, from 0 to 1. They get deeper further down, so that a
/// message changes its color a little while it's scrolled, as if there were light at the top. The words on it have to be
/// easy to read everywhere, so it gets lighter instead if they are dark.
fn said_at(said: Hsla, words: Hsla, at: f32) -> Hsla {
    let toward = if words.l > 0.5 { 0. } else { 1. };
    Hsla { l: said.l + (toward - said.l) * 0.16 * at.clamp(0., 1.), ..said }
}

/// Three dots for somebody who is writing. They go up and down one after the other, like something that floats. The
/// graphics card moves them, so nothing around them is drawn again.
pub fn dots(color: Hsla) -> impl IntoElement {
    /// It turns around the middle of the drawing, which it is a little beside.
    const DOT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="22" height="22" viewBox="0 0 22 22"><circle cx="11" cy="7.4" r="7"/></svg>"##;
    /// How far each one is behind the one before it, in degrees.
    const BEHIND: f32 = 75.;
    div()
        .flex()
        .items_center()
        .gap(px(1.))
        .h(high(20.))
        .children((0..3).map(move |index| {
            let from = Transformation::rotate(radians((-BEHIND * index as f32).to_radians()));
            let turns = TimedTransformation::rotation(Duration::from_millis(1300), from);
            svg().data(DOT).flex_none().size(px(11.)).text_color(color.opacity(0.75)).with_timed_transformation(turns)
        }))
        .child(moves_in_lists())
}
