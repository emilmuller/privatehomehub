//! What forms that ask the hub have in common.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, SharedString, Task, Window};
use hub_client::Error;
use hub_ui::{Notice, Tone};

use crate::{AskHub, failure};

/// The one thing that a form asks the hub for right now, and what went wrong with the last one.
#[derive(Default)]
pub struct Errand {
    /// Nobody wants the answer any more once this is gone.
    going: Option<Task<()>>,
    pub trouble: Option<SharedString>,
}

impl Errand {
    /// For a form that opens because something went wrong.
    pub fn after(trouble: Option<SharedString>) -> Self {
        Self { going: None, trouble }
    }

    pub fn is_busy(&self) -> bool {
        self.going.is_some()
    }

    /// For what takes more than one call. Whoever does it says when it [`ends`](Self::ends).
    pub fn begins(&mut self, going: Task<()>) {
        *self = Self { going: Some(going), trouble: None };
    }

    pub fn ends(&mut self) {
        self.going = None;
    }

    /// What went wrong, to show above the buttons.
    pub fn notice(&self) -> Option<Notice> {
        self.trouble.clone().map(|words| Notice::new(Tone::Critical, words))
    }
}

/// A form that asks the hub for one thing at a time.
pub trait HubForm: Sized + 'static {
    fn errand(&mut self) -> &mut Errand;

    /// What Enter and the main button do.
    fn go_on(&mut self, window: &mut Window, cx: &mut Context<Self>);

    /// For a form that does more about it than to show what it was.
    fn went_wrong(&mut self, _: &Error) {}

    /// A field in which Enter goes on. What went wrong before is gone as soon as somebody types.
    fn field(example: impl Into<SharedString>, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        let state = cx.new(|cx| InputState::new(window, cx).placeholder(example));
        cx.subscribe_in(&state, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.go_on(window, cx),
            InputEvent::Change => {
                this.errand().trouble = None;
                cx.notify();
            }
            _ => {}
        })
        .detach();
        state
    }

    /// Asks the hub, and then does something with what it said, unless somebody went somewhere else before that.
    fn run<T: Send + 'static>(
        &mut self,
        call: impl Future<Output = Result<T, Error>> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let going = cx.ask_in(window, call, |this, answer, window, cx| {
            this.errand().ends();
            match answer {
                Ok(value) => done(this, value, window, cx),
                Err(error) => {
                    this.errand().trouble = Some(failure(&error, cx));
                    this.went_wrong(&error);
                }
            }
            cx.notify();
        });
        self.errand().begins(going);
        cx.notify();
    }
}
