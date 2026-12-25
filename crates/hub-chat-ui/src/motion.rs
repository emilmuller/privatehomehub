use std::time::{Duration, Instant};

use gpui_kit::component::message_scroller::MessageScrollerState;
use gpui_kit::prelude::*;
use gpui_kit::{App, Div, Entity, ListOffset, Pixels, Window, base::motion::Transition};

/// For what follows the pointer or the keyboard.
pub fn quick() -> Transition {
    Transition::new(Duration::from_millis(140))
}

/// Longer than anything takes to open with [`quick`].
pub const FOLDING: Duration = Duration::from_millis(200);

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

/// For what moves to another place.
pub fn smooth() -> Transition {
    Transition::new(Duration::from_millis(300))
}

const APPEARING: Duration = Duration::from_millis(240);

/// Lets something that was made at `born` rise into its place. A list forgets what is out of view, so this goes by the
/// time instead of by whether it was drawn before: nothing appears twice because somebody scrolls.
pub fn appear(element: Div, born: Option<Instant>, way: Pixels, window: &Window, cx: &App) -> Div {
    let Some(age) = born.map(|born| born.elapsed()).filter(|age| *age < APPEARING && !cx.reduce_motion()) else {
        return element;
    };
    window.request_animation_frame();
    let left = (1.0 - age.as_secs_f32() / APPEARING.as_secs_f32()).powi(3);
    element.relative().top(way * left).opacity(1.0 - left)
}
