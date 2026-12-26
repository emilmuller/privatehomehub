//! What opens in front of a window, such as a menu.
//!
//! Glass shows what is behind it, and that is only known inside of the window. So things stay there, and only leave it
//! when they have no room, such as a long menu in a small window.

use gpui_kit::prelude::*;
use gpui_kit::{Deferred, ElementId, Hsla, Pixels, Point, Pose, Size, Window, anchored, deferred, div, posed, px};

use crate::motion::{Appears, Opener, PHOTO_CLOSES, PHOTO_OPENS};

/// How much room there has to be between something and the edge of its window.
pub(crate) const MARGIN: Pixels = px(8.);

/// Draws something in front of the window, and beyond it if the window is smaller than what it `needs`, about.
pub fn in_front(content: impl IntoElement, needs: Size<Pixels>, window: &Window) -> Deferred {
    let room = window.viewport_size();
    leaves(content, room.width < needs.width + MARGIN * 2. || room.height < needs.height + MARGIN * 2.)
}

/// The same for something that knows by itself whether it has to leave the window.
pub(crate) fn leaves(content: impl IntoElement, has_to: bool) -> Deferred {
    let front = deferred(content).with_priority(2);
    if has_to { front.beyond_window() } else { front }
}

/// Something as large as the window, above everything else in it, such as a photo that somebody looks at. It comes out of
/// what was clicked and goes back there, while the window behind it gets the color of the `ground`.
pub fn over_window(
    id: impl Into<ElementId>,
    opener: Opener,
    ground: Hsla,
    content: impl IntoElement,
    window: &Window,
) -> Deferred {
    let id = id.into();
    let Size { width, height } = window.viewport_size();
    let ground = posed((id.clone(), "ground"), div().absolute().inset_0().bg(ground));
    let ground = ground.comes(Pose::AWAY, PHOTO_OPENS).goes(Pose::AWAY, PHOTO_CLOSES);
    let content = div().relative().size_full().child(content).zooms_out_of(opener, id, window);
    let whole = div().relative().occlude().w(width).h(height).child(ground).child(content);
    deferred(anchored().position(Point::default()).child(whole)).with_priority(3)
}
