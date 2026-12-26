//! What opens in front of a window, such as a menu.
//!
//! Glass shows what is behind it, and that is only known inside of the window. So things stay there, and only leave it
//! when they have no room, such as a long menu in a small window.

use gpui_kit::prelude::*;
use gpui_kit::{
    Context, Deferred, ElementId, Pixels, Point, Pose, Size, Window, anchored, black, deferred, div, posed, px,
};

use crate::{
    motion::{Appears, Opener, PHOTO_CLOSES, PHOTO_OPENS},
    on_photo::{keeps_style, over_photo},
};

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

/// Something as large as the window, above everything else in it, such as a photo that somebody looks at. It comes out of
/// what was clicked and goes back there, while the window behind it gets almost black, also by day.
pub fn over_window<V, E: IntoElement>(
    id: impl Into<ElementId>,
    opener: Opener,
    window: &mut Window,
    cx: &mut Context<V>,
    draw: impl FnOnce(&mut Window, &mut Context<V>) -> E,
) -> Deferred {
    let id = id.into();
    let content = over_photo(cx, |cx| draw(window, cx));
    let Size { width, height } = window.viewport_size();
    let ground = posed((id.clone(), "ground"), div().absolute().inset_0().bg(black().opacity(0.94)));
    let ground = ground.comes(Pose::AWAY, PHOTO_OPENS).goes(Pose::AWAY, PHOTO_CLOSES);
    let content = div().relative().size_full().child(content).zooms_out_of(opener, id, window);
    let whole = div().relative().occlude().w(width).h(height).child(ground).child(content);
    foremost(anchored().position(Point::default()).child(whole), 3)
}
