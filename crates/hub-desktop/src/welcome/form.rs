use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Focusable, SharedString, Window};

/// Every field the way in ever asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// An invitation link or the address of a hub.
    Place,
    HubName,
    Name,
    Username,
    Password,
    /// The name or address of a small computer that gets the hub.
    Computer,
    /// Who may use that one.
    Login,
    /// What the family calls the AI of its home.
    Assistant,
    /// Where a backup is on the computer of the hub.
    Folder,
    /// What opens it.
    RecoveryKey,
    /// What somebody has for the day they forget their password.
    RecoveryCode,
}

const ALL: [Ask; 11] = [
    Ask::Place,
    Ask::HubName,
    Ask::Name,
    Ask::Username,
    Ask::Password,
    Ask::Computer,
    Ask::Login,
    Ask::Assistant,
    Ask::Folder,
    Ask::RecoveryKey,
    Ask::RecoveryCode,
];

pub struct Form([Entity<InputState>; ALL.len()]);

impl Form {
    /// `on_enter` and `on_change` hear which field it was.
    pub fn new<V: 'static>(
        window: &mut Window,
        cx: &mut Context<V>,
        on_enter: fn(&mut V, Ask, &mut Window, &mut Context<V>),
        on_change: fn(&mut V, Ask, &mut Window, &mut Context<V>),
    ) -> Self {
        Self(ALL.map(|ask| {
            let example = match ask {
                Ask::Place => "homehub://join/…",
                Ask::HubName => "Our home",
                Ask::Computer => "raspberrypi.local",
                Ask::Assistant => "Assistant",
                Ask::RecoveryKey | Ask::RecoveryCode => "XXXX-XXXX-XXXX-…",
                _ => "",
            };
            let state = cx.new(|cx| InputState::new(window, cx).placeholder(example).masked(ask == Ask::Password));
            cx.subscribe_in(&state, window, move |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => on_enter(this, ask, window, cx),
                InputEvent::Change => on_change(this, ask, window, cx),
                _ => {}
            })
            .detach();
            state
        }))
    }

    pub fn state(&self, ask: Ask) -> &Entity<InputState> {
        &self.0[ask as usize]
    }

    pub fn text(&self, ask: Ask, cx: &App) -> SharedString {
        self.state(ask).read(cx).value()
    }

    pub fn is_empty(&self, ask: Ask, cx: &App) -> bool {
        self.text(ask, cx).trim().is_empty()
    }

    pub fn set(&self, ask: Ask, text: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
        let text = text.into();
        self.state(ask).update(cx, |state, cx| state.set_value(text, window, cx));
    }

    pub fn is_focused(&self, ask: Ask, window: &Window, cx: &App) -> bool {
        self.state(ask).focus_handle(cx).is_focused(window)
    }

    pub fn focus(&self, ask: Ask, window: &mut Window, cx: &mut App) {
        self.state(ask).update(cx, |state, cx| state.focus(window, cx));
    }
}
