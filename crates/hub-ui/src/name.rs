//! Asking for a name, in a dialog.

use std::rc::Rc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Focusable, SharedString, Subscription, Task, Window, div, px};

use crate::{Asked, Button, Choice, Field, Notice, Picked, Tone, close_dialog, dialog_buttons, open_dialog, smooth};

/// A dialog that asks for a name, or for something else as short as one.
pub struct AskName {
    title: SharedString,
    label: SharedString,
    button: SharedString,
    now: SharedString,
    can_be_empty: bool,
    hint: Option<SharedString>,
    choice: Option<Also>,
}

/// What else somebody decides with the name.
struct Also {
    label: SharedString,
    options: Vec<Picked>,
    selected: usize,
    on_pick: Rc<dyn Fn(usize)>,
}

impl AskName {
    /// `button` says what happens with the name, such as “Create”.
    pub fn new(
        title: impl Into<SharedString>,
        label: impl Into<SharedString>,
        button: impl Into<SharedString>,
    ) -> Self {
        Self {
            title: title.into(),
            label: label.into(),
            button: button.into(),
            now: SharedString::default(),
            can_be_empty: false,
            hint: None,
            choice: None,
        }
    }

    /// What it is called now, to change it.
    pub fn now(self, name: impl Into<SharedString>) -> Self {
        Self { now: name.into(), ..self }
    }

    /// For what something doesn't need to have. Nobody can take it away otherwise.
    pub fn can_be_empty(self) -> Self {
        Self { can_be_empty: true, ..self }
    }

    /// A line below the field, such as who can see what gets this name.
    pub fn hint(self, hint: impl Into<SharedString>) -> Self {
        Self { hint: Some(hint.into()), ..self }
    }

    /// With one more choice below the name, such as the floor of a room. `on_pick` hears of it when it is another one than
    /// `selected`, before the name is saved.
    pub fn choice(
        self,
        label: impl Into<SharedString>,
        options: Vec<Picked>,
        selected: usize,
        on_pick: impl Fn(usize) + 'static,
    ) -> Self {
        let choice = Also { label: label.into(), options, selected, on_pick: Rc::new(on_pick) };
        Self { choice: Some(choice), ..self }
    }

    /// Opens the dialog. It stays until `save` has worked, and shows why if it did not, so nobody has to type a name
    /// twice. Then `then` goes on in the window that asked.
    pub fn ask<T: 'static>(
        self,
        save: impl Fn(String, &mut App) -> Task<Result<T, SharedString>> + 'static,
        then: impl Fn(T, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (here, then) = (window.window_handle(), Rc::new(then));
        let save = move |name: String, cx: &mut App| {
            let (saved, then) = (save(name, cx), then.clone());
            cx.spawn(async move |_| {
                let saved = saved.await?;
                let go_on: Box<dyn FnOnce(&mut App)> = Box::new(move |cx| {
                    let _ = here.update(cx, |_, window, cx| {
                        window.activate_window();
                        then(saved, window, cx);
                    });
                });
                Ok(go_on)
            })
        };
        let Self { title, label, button, now, can_be_empty, hint, choice } = self;
        let make = move |window: &mut Window, cx: &mut App| {
            let form = cx.new(|cx| {
                let form = NameForm::new(label, button, now, Box::new(save), window, cx);
                NameForm { can_be_empty, hint, choice, ..form }
            });
            let focus = form.focus_handle(cx);
            Asked::focused(form, focus)
        };
        open_dialog(title, px(420.), make, window, cx);
    }
}

type GoOn = Box<dyn FnOnce(&mut App)>;
type Save = Box<dyn Fn(String, &mut App) -> Task<Result<GoOn, SharedString>>>;

/// The inside of the dialog.
struct NameForm {
    name: Entity<InputState>,
    label: SharedString,
    button: SharedString,
    can_be_empty: bool,
    hint: Option<SharedString>,
    choice: Option<Also>,
    save: Save,
    /// Under way.
    saving: Option<Task<()>>,
    trouble: Option<SharedString>,
    _changes: Subscription,
}

impl NameForm {
    fn new(
        label: SharedString,
        button: SharedString,
        now: SharedString,
        save: Save,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(now, window, cx);
            state
        });
        let changes = cx.subscribe_in(&name, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.done(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        Self {
            name,
            label,
            button,
            can_be_empty: false,
            hint: None,
            choice: None,
            save,
            saving: None,
            trouble: None,
            _changes: changes,
        }
    }

    fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        if (name.is_empty() && !self.can_be_empty) || self.saving.is_some() {
            return;
        }
        let saved = (self.save)(name, cx);
        self.saving = Some(cx.spawn_in(window, async move |this, cx| {
            let saved = saved.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match saved {
                    Ok(go_on) => {
                        close_dialog(window, cx);
                        cx.defer(go_on);
                    }
                    Err(why) => {
                        this.saving = None;
                        this.trouble = Some(why);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}

impl Focusable for NameForm {
    fn focus_handle(&self, cx: &App) -> gpui_kit::FocusHandle {
        self.name.focus_handle(cx)
    }
}

impl Render for NameForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lacks_name = !self.can_be_empty && self.name.read(cx).value().trim().is_empty();
        let trouble = self.trouble.clone().map(|why| Notice::new(Tone::Critical, "Couldn't save").text(why));
        let field = Field::new(&self.name, self.label.clone());
        let choice = self.choice.as_ref().map(|Also { label, options, selected, on_pick }| {
            let (this, on_pick) = (cx.weak_entity(), on_pick.clone());
            Choice::new("name-choice", options.clone(), Some(*selected)).label(label.clone()).on_pick(
                move |index, _, cx| {
                    on_pick(index);
                    let _ = this.update(cx, |this, cx| {
                        this.choice.iter_mut().for_each(|choice| choice.selected = index);
                        cx.notify();
                    });
                },
            )
        });
        div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(match &self.hint {
                Some(hint) => field.hint(hint.clone()),
                None => field,
            })
            .children(choice)
            .child(smooth("name-trouble").in_gap(px(20.)).children(trouble))
            .child(dialog_buttons(
                Button::new("name-done", self.button.clone())
                    .primary()
                    .busy(self.saving.is_some())
                    .disabled(lacks_name)
                    .on_click(cx.listener(|this, _, window, cx| this.done(window, cx))),
                Button::cancel("name-cancel").on_click(|_, window, cx| close_dialog(window, cx)),
                None,
                cx,
            ))
    }
}
