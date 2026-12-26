use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::prelude::*;
use gpui_kit::{Bounds, Pixels, ScrollHandle, canvas, point, px};

/// Scrolls to something that has just appeared, or has grown, such as a field to write in below the edge of the window.
/// After that people can scroll away from it.
#[derive(Clone, Default)]
pub struct InView(Rc<Cell<Option<(Pixels, Instant)>>>);

/// What is new in a list needs a moment until all of it is there, and only then can the area scroll that far.
const SETTLES: Duration = Duration::from_millis(500);

impl InView {
    /// Goes into what should be seen, which has to be `relative`. It is in the area that `scroll` moves.
    pub fn mark(&self, scroll: &ScrollHandle) -> impl IntoElement + use<> {
        let (seen, scroll) = (self.0.clone(), scroll.clone());
        canvas(
            move |bounds, window, _| {
                let height = bounds.size.height;
                let since = seen.get().filter(|(before, _)| *before == height).map(|(_, since)| since);
                let since = since.unwrap_or_else(Instant::now);
                seen.set(Some((height, since)));
                if since.elapsed() > SETTLES {
                    return;
                }
                let by = way_to(bounds, scroll.bounds());
                if by != px(0.) {
                    let offset = scroll.offset();
                    scroll.set_offset(point(offset.x, offset.y - by));
                    window.request_animation_frame();
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0()
    }
}

/// How far down something is from where it can be seen, with a little room around it. Its beginning matters most.
pub(crate) fn way_to(what: Bounds<Pixels>, view: Bounds<Pixels>) -> Pixels {
    const ROOM: Pixels = px(16.);
    let below = (what.bottom() + ROOM - view.bottom()).max(px(0.));
    let above = what.top() - ROOM - view.top();
    below.min(above)
}

#[cfg(test)]
mod tests {
    use gpui_kit::size;

    use super::*;

    #[test]
    fn only_what_cannot_be_seen_moves() {
        let at = |top: f32, height: f32| Bounds::new(point(px(0.), px(top)), size(px(10.), px(height)));
        let view = at(100., 400.);
        assert_eq!(way_to(at(200., 50.), view), px(0.));
        assert_eq!(way_to(at(480., 50.), view), px(46.));
        assert_eq!(way_to(at(50., 50.), view), px(-66.));
        // Something larger than the view begins at its top.
        assert_eq!(way_to(at(300., 900.), view), px(184.));
    }
}
