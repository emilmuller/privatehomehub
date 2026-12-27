//! What opens in front of a window, such as a menu.
//!
//! Glass shows what is behind it, and that is only known inside of the window. So things stay there, and only leave it
//! when they have no room, such as a long menu in a small window.

use gpui_kit::prelude::*;
use gpui_kit::{Deferred, Pixels, Size, Window, deferred, px};

use crate::on_photo::keeps_style;

/// How much room there has to be between something and the edge of its window.
pub(crate) const MARGIN: Pixels = px(8.);

/// Draws something above everything else in its window, also if it is made somewhere deep inside of it. What has a higher
/// `priority` lies above the rest.
pub fn foremost(content: impl IntoElement, priority: usize) -> Deferred {
    deferred(keeps_style(content)).with_priority(priority)
}

/// Draws something in front of the window, and beyond it if the window is smaller than what it `needs`, about.
pub fn in_front(content: impl IntoElement, needs: Size<Pixels>, window: &Window) -> Deferred {
    let room = window.viewport_size();
    leaves(content, room.width < needs.width + MARGIN * 2. || room.height < needs.height + MARGIN * 2.)
}

/// The same for something that knows by itself whether it has to leave the window.
pub(crate) fn leaves(content: impl IntoElement, has_to: bool) -> Deferred {
    let front = foremost(content, 2);
    if has_to { front.beyond_window() } else { front }
}
