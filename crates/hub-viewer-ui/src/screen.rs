use std::time::Duration;

use gpui_kit::{App, Context, Pixels, Point, Task, Window};
use hub_ui::motion::{Moving, USUAL};

/// How long the pointer rests on a full screen before nothing but the picture is there.
const PATIENCE: Duration = Duration::from_millis(2200);

/// What is around a picture, which goes away on a full screen.
pub struct Screen {
    /// 1 when it has the whole screen for itself.
    full: Moving,
    /// The buttons and the small pictures.
    tools: Moving,
    /// Where the pointer was, and the wait until it has rested for long enough.
    pointer: Option<Point<Pixels>>,
    resting: Option<Task<()>>,
    /// It is about to get the whole screen.
    waits: bool,
}

/// A view with a [`Screen`].
pub trait Fills: Sized + 'static {
    fn screen(&mut self) -> &mut Screen;

    /// Whether the tools may go away while the pointer rests. Not while somebody does something with one of them.
    fn may_rest(&self) -> bool {
        true
    }
}

impl Screen {
    pub fn new(window: &Window) -> Self {
        let full = Moving::at_rest(f32::from(window.is_fullscreen()));
        Self { full, tools: Moving::at_rest(1.), pointer: None, resting: None, waits: false }
    }

    /// For something that is about to get the whole screen, with nothing but the picture on it.
    pub fn is_coming() -> Self {
        let (full, tools) = (Moving::at_rest(1.), Moving::at_rest(0.));
        Self { full, tools, pointer: None, resting: None, waits: true }
    }

    pub fn is_full(&self) -> bool {
        self.full.target() == 1.
    }

    /// How far it is on its way to the full screen, from 0 to 1.
    pub fn full(&self, window: &Window, cx: &App) -> f32 {
        self.full.at(window, cx)
    }

    /// How much of the tools can be seen, from 0 to 1.
    pub fn tools(&self, window: &Window, cx: &App) -> f32 {
        self.tools.at(window, cx)
    }

    pub fn show_tools(&mut self, shows: bool, cx: &App) {
        self.tools.send(f32::from(shows), USUAL, cx);
    }

    /// Follows the window into the full screen and back, whoever asked for it. Call it while drawing. Says whether it is
    /// full now if that has changed.
    pub fn follow<V: Fills>(this: &mut V, window: &Window, cx: &mut Context<V>) -> Option<bool> {
        let is_full = window.is_fullscreen();
        let screen = this.screen();
        screen.waits &= !is_full;
        if screen.waits || screen.is_full() == is_full {
            return None;
        }
        screen.full.send(f32::from(is_full), USUAL, cx);
        screen.show_tools(true, cx);
        screen.pointer = None;
        screen.resting = None;
        if is_full {
            Self::rest(this, cx);
        }
        Some(is_full)
    }

    /// The pointer moved, so everything is there again for a while.
    pub fn wake<V: Fills>(this: &mut V, pointer: Point<Pixels>, cx: &mut Context<V>) {
        let screen = this.screen();
        // Systems also say that it moved when something else moved under it.
        if screen.pointer.replace(pointer) == Some(pointer) {
            return;
        }
        if screen.tools.target() < 1. {
            screen.show_tools(true, cx);
            cx.notify();
        }
        Self::rest(this, cx);
    }

    fn rest<V: Fills>(this: &mut V, cx: &mut Context<V>) {
        this.screen().resting = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PATIENCE).await;
            let _ = this.update(cx, |this, cx| {
                if this.screen().is_full() && this.may_rest() {
                    this.screen().show_tools(false, cx);
                    cx.notify();
                }
            });
        }));
    }
}
