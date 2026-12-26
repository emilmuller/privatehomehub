//! One line to fill in, with a button beside it, for a small sheet that floats.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, EventEmitter, SharedString, Task, Window, div, px};
use hub_ui::{Button, Field, Notice, Tone, smooth};

/// Does something with what was written, or says what is wrong with it.
type Save = Box<dyn Fn(String, &mut App) -> Task<Result<(), SharedString>>>;

pub struct OneLine {
    field: Entity<InputState>,
    label: &'static str,
    save: Save,
    busy: bool,
    trouble: Option<SharedString>,
}

/// It worked, and the sheet may go.
pub struct Saved;

impl EventEmitter<Saved> for OneLine {}

impl OneLine {
    pub fn new(
        label: &'static str,
        example: &'static str,
        save: impl Fn(String, &mut App) -> Task<Result<(), SharedString>> + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = cx.new(|cx| InputState::new(window, cx).placeholder(example));
        cx.subscribe_in(&field, window, |this, _, event: &InputEvent, _, cx| match event {
            InputEvent::PressEnter { .. } => this.save(cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        })
        .detach();
        Self { field, label, save: Box::new(save), busy: false, trouble: None }
    }

    /// Starts over with this text, ready to be typed in.
    pub fn start(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.trouble = None;
        self.field.update(cx, |field, cx| {
            field.set_value(text.to_owned(), window, cx);
            field.focus(window, cx);
        });
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let text = self.field.read(cx).value().trim().to_owned();
        if text.is_empty() || self.busy {
            return;
        }
        (self.busy, self.trouble) = (true, None);
        let saved = (self.save)(text, cx);
        cx.spawn(async move |this, cx| {
            let answer = saved.await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match answer {
                    Ok(()) => cx.emit(Saved),
                    Err(words) => this.trouble = Some(words),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }
}

impl Render for OneLine {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let field = div().flex_1().child(Field::new(&self.field, self.label).disabled(self.busy));
        let is_empty = self.field.read(cx).value().trim().is_empty();
        let button = Button::new("save", "Save")
            .primary()
            .large()
            .busy(self.busy)
            .needs(is_empty.then(|| format!("Fill in “{}”", self.label)))
            .on_click(cx.listener(|this, _, _, cx| this.save(cx)));
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, words));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(div().flex().items_end().gap(px(8.)).child(field).child(button))
            .child(smooth("trouble").in_gap(px(12.)).children(trouble))
    }
}
