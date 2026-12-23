//! What the family calls its assistant, and what it looks like. Anybody at home can give it a name and a picture, and
//! everybody sees it at once.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Pixels, SharedString, Window, div, px};
use hub_app::{Account, HomeAssistant, failure, online};
use hub_client::protocol::clean_name;
use hub_files_ui::choose_picture;
use hub_ui::{ActiveStyle, Button, Card, Changeable, Field, Notice, StyledText, Tone};

const FACE: Pixels = px(48.);

/// A card with the name and the picture of the assistant, for wherever a home is set up or changed.
pub struct Naming {
    name: Entity<InputState>,
    /// What it was called when the field was filled in, to notice when somebody else changes it.
    known: SharedString,
    is_saving: bool,
    trouble: Option<SharedString>,
}

impl Naming {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let known = HomeAssistant::name(cx);
        let name = cx.new(|cx| InputState::new(window, cx).default_value(known.clone()));
        cx.subscribe_in(&name, window, |this, _, event: &InputEvent, _, cx| match event {
            InputEvent::PressEnter { .. } => this.save(cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        })
        .detach();
        cx.observe_global_in::<HomeAssistant>(window, |this, window, cx| {
            let now = HomeAssistant::name(cx);
            // Nobody loses what they are typing.
            if this.name.read(cx).value() == this.known {
                this.name.update(cx, |name, cx| name.set_value(now.clone(), window, cx));
            }
            this.known = now;
            cx.notify();
        })
        .detach();
        Self { name, known, is_saving: false, trouble: None }
    }

    fn new_name(&self, cx: &Context<Self>) -> Option<String> {
        clean_name(&self.name.read(cx).value()).ok().filter(|name| *name != self.known.as_ref())
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.new_name(cx).filter(|_| !self.is_saving) else { return };
        (self.is_saving, self.trouble) = (true, None);
        let session = Account::session(cx);
        let call = online(cx, async move { session.name_assistant(&name).await });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                this.is_saving = false;
                this.trouble = answer.err().map(|error| failure(&error, cx));
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }
}

impl Render for Naming {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let is_changed = self.new_name(cx).is_some() || self.is_saving;
        let face = HomeAssistant::face("naming-face", FACE, cx).working(self.is_saving);
        let face = Changeable::around("change-face", "Choose a picture for it", face, FACE, |_, window, cx| {
            if let Some(person) = HomeAssistant::person(cx).cloned() {
                choose_picture(person, None, window, cx);
            }
        });
        let field = div()
            .flex()
            .items_end()
            .gap(px(14.))
            .child(face)
            .child(div().flex_1().min_w_0().child(Field::new(&self.name, "What do you call it?")))
            .when(is_changed, |this| {
                let save = Button::new("save-name", "Save")
                    .primary()
                    .busy(self.is_saving)
                    .on_click(cx.listener(|this, _, _, cx| this.save(cx)));
                this.child(div().flex_none().pb(px(4.)).child(save))
            });
        let words = "The same for everybody at home. In a chat with others it answers when somebody calls it.";
        let card = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(field)
            .child(div().pl(FACE + px(14.)).text_caption(&style).child(words))
            .children(
                self.trouble.clone().map(|trouble| Notice::new(Tone::Caution, "That did not work").text(trouble)),
            );
        Card::new().child(card)
    }
}
