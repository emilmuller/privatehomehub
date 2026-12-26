//! A white drawing on a small tile with a color, as beside the names of settings on a Mac.

use gpui_kit::prelude::*;
use gpui_kit::{Hsla, Pixels, div, linear_color_stop, linear_gradient, px, white};

use crate::{Icon, motion::blend};

/// The drawing is white, so the color must not be too light.
pub fn icon_tile(icon: Icon, color: impl Into<Hsla>, size: Pixels) -> impl IntoElement {
    let color = color.into();
    let above = blend(color, white(), 0.18);
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(size)
        .rounded(size * 0.27)
        .bg(linear_gradient(180., linear_color_stop(above, 0.), linear_color_stop(color, 1.)))
        .child(icon.size(px((f32::from(size) * 0.66).round())).plain().text_color(white()))
}
