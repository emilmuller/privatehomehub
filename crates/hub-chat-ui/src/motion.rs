use std::time::Duration;

use gpui_kit::component::message_scroller::MessageScrollerState;
use gpui_kit::{App, Div, Entity, ListOffset, Pixels, Pose, Posed, Window, posed};
use hub_tasks::Instant;
use hub_ui::{height_below, motion::USUAL};

/// Longer than anything in a chat takes to open or close, which makes room as in a list, see [`ROOM`](hub_ui::motion::ROOM).
pub const FOLDING: Duration = Duration::from_millis(220);

/// Keeps a chat where it is while something in it opens or closes, so that what somebody has clicked stays under the
/// pointer. Its end is still in view when that begins, so the chat would follow it and push everything else away.
#[derive(Default)]
pub struct Held(Option<Hold>);

struct Hold {
    top: ListOffset,
    since: Instant,
    /// Whether its end was in view.
    is_at_end: bool,
    /// How much of it was behind the field, once it is drawn.
    below: Option<Pixels>,
}

impl Held {
    pub fn begin(&mut self, scroller: &Entity<MessageScrollerState>, cx: &App) {
        let scroller = scroller.read(cx);
        let (top, is_at_end) = (scroller.logical_scroll_top(), !scroller.is_scrolled_up());
        self.0 = Some(Hold { top, since: Instant::now(), is_at_end, below: None });
    }

    /// To be called each time before the chat is drawn.
    pub fn keep(&mut self, scroller: &Entity<MessageScrollerState>, window: &Window, cx: &mut App) {
        let Some(Hold { top, since, is_at_end, below }) = &mut self.0 else { return };
        let now = height_below(window);
        if *is_at_end && *below.get_or_insert(now) != now {
            // Something opens above the field at the same time, and would hide the end for good.
            scroller.update(cx, |scroller, cx| scroller.scroll_to_end(cx));
            self.0 = None;
            return;
        }
        if since.elapsed() <= FOLDING {
            window.request_animation_frame();
            scroller.update(cx, |scroller, cx| scroller.scroll_to_offset(*top, cx));
            return;
        }
        // Holding it has ended that it follows. If the end is still in view, it goes on with that.
        if *is_at_end && !scroller.read(cx).is_scrolled_up() {
            scroller.update(cx, |scroller, cx| scroller.scroll_to_end(cx));
        }
        self.0 = None;
    }
}

/// What was made longer ago than this is no longer new.
const NEW: Duration = Duration::from_millis(300);

/// Fades in a row that was made at `born`. A list forgets what is out of view, so this also goes by the time: nothing
/// appears twice because somebody scrolls.
pub fn appear(id: u64, element: Div, born: Option<Instant>) -> Posed {
    let row = posed(("row", id), element);
    if is_new(born) { row.comes(Pose::AWAY, USUAL) } else { row }
}

/// Whether something that was made at `born` has only just come.
pub fn is_new(born: Option<Instant>) -> bool {
    born.is_some_and(|born| born.elapsed() < NEW)
}
