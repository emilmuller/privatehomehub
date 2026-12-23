//! Asking for a name, in a dialog.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Focusable, SharedString, Subscription, Window, div, px};

use crate::{Asked, Button, Field, close_dialog, dialog_buttons, open_dialog};

/// Asks for a name in a dialog.
pub fn ask_name(
    title: &'static str,
    make: impl FnOnce(&mut Window, &mut Context<NameForm>) -> NameForm + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let make = |window: &mut Window, cx: &mut App| {
        let form = cx.new(|cx| make(window, cx));
        let focus = form.focus_handle(cx);
        Asked::focused(form, focus)
    };
    open_dialog(title, px(420.), make, window, cx);
}

type OnName = Box<dyn Fn(String, &mut Window, &mut App)>;

/// The inside of a dialog that asks for a name.
pub struct NameForm {
    name: Entity<InputState>,
    label: SharedString,
    button: SharedString,
    busy: bool,
    on_name: OnName,
    _changes: Subscription,
}

impl NameForm {
    pub fn new(
        label: impl Into<SharedString>,
        button: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_name: impl Fn(String, &mut Window, &mut App) + 'static,
    ) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx));
        let changes = cx.subscribe_in(&name, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.done(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        let (label, button) = (label.into(), button.into());
        Self { name, label, button, busy: false, on_name: Box::new(on_name), _changes: changes }
    }

    pub fn starting_with(self, name: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        self.name.update(cx, |state, cx| state.set_value(name.to_owned(), window, cx));
        self
    }

    fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        if !name.is_empty() && !self.busy {
            self.busy = true;
            (self.on_name)(name, window, cx);
            cx.notify();
        }
    }
}

impl Focusable for NameForm {
    fn focus_handle(&self, cx: &App) -> gpui_kit::FocusHandle {
        self.name.focus_handle(cx)
    }
}

impl Render for NameForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let empty = self.name.read(cx).value().trim().is_empty();
        div().flex().flex_col().gap(px(20.)).child(Field::new(&self.name, self.label.clone())).child(dialog_buttons(
            Button::new("name-done", self.button.clone())
                .primary()
                .busy(self.busy)
                .disabled(empty)
                .on_click(cx.listener(|this, _, window, cx| this.done(window, cx))),
            Button::new("name-cancel", "Cancel").on_click(|_, window, cx| close_dialog(window, cx)),
            None,
            cx,
        ))
    }
}
