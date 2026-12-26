//! The lowest layer of a window: frosted where the system shows what is behind it, see `window_glass.rs`, and one solid
//! color otherwise.

use gpui_kit::prelude::*;
use gpui_kit::{App, Window, canvas, fill};

use crate::{
    ActiveStyle,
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
        None => window.paint_quad(fill(bounds, cx.style().colors.window)),
    };
    canvas(|_, _, _| {}, paint).absolute().inset_0()
}
