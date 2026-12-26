use std::time::{Duration, Instant};

use gpui_kit::component::message_scroller::MessageScrollerState;
use gpui_kit::prelude::*;
use gpui_kit::{App, Div, Entity, ListOffset, Window};
use hub_ui::motion::{Moves as _, USUAL};

/// Longer than anything in a chat takes to open or close, which makes room as in a list, see [`ROOM`](hub_ui::motion::ROOM).
pub const FOLDING: Duration = Duration::from_millis(220);

/// Keeps a chat where it is while something in it opens or closes, so that what somebody has clicked stays under the
/// pointer. Its end is still in view when that begins, so the chat would follow it and push everything else away.
#[derive(Default)]
pub struct Held(Option<(ListOffset, Instant)>);

impl Held {
    pub fn begin(&mut self, scroller: &Entity<MessageScrollerState>, cx: &App) {
        self.0 = Some((scroller.read(cx).logical_scroll_top(), Instant::now()));
    }

    /// To be called each time before the chat is drawn.
    pub fn keep(&mut self, scroller: &Entity<MessageScrollerState>, cx: &mut App) {
        let Some((top, since)) = self.0 else { return };
        scroller.update(cx, |scroller, cx| scroller.scroll_to_offset(top, cx));
        if since.elapsed() > FOLDING {
            self.0 = None;
        }
    }
}

/// Fades in what was made at `born`. A list forgets what is out of view, so this goes by the time instead of by whether it
/// was drawn before: nothing appears twice because somebody scrolls.
pub fn appear(element: Div, born: Option<Instant>, window: &Window, cx: &App) -> Div {
    let age = born.map(|born| born.elapsed()).filter(|age| *age < USUAL.takes() && !cx.reduce_motion());
    let Some(age) = age else { return element };
    window.request_animation_frame();
    element.opacity(USUAL.share(age))
}
