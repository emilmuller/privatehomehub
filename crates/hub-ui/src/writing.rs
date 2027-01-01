//! Where people write a message. As in macOS it is not one box: a round button for what goes along, the field, and a round
//! button that sends it float beside each other, each on a glass of its own.

use std::rc::Rc;

use gpui_kit::base::motion::transition;
use gpui_kit::component::{input::TextareaState, tooltip::Tooltip};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Bounds, ClickEvent, Div, Entity, HitboxBehavior, Pixels, Posed, Role, SharedString, Window, canvas, div, px,
};

use crate::{
    ActiveStyle, Icon, Style,
    glass::capsule,
    motion::{Appears, Moves as _, TINT},
    progress_ring_on,
    tools::bare_tool,
};

/// Between the buttons and the field.
const GAP: Pixels = px(8.);

/// How high one line is, with the buttons beside it.
pub fn writing_height(style: &Style) -> Pixels {
    style.metrics.tool_height
}

/// Puts `field` between the two buttons, which stay beside its last line. `text` is what somebody writes in it.
pub fn writing_bar(
    before: impl IntoElement,
    (text, field): (&Entity<TextareaState>, impl IntoElement),
    after: impl IntoElement,
) -> Div {
    let field = div().relative().flex_1().min_w_0().child(over_messages(text)).child(field);
    div().w_full().flex().items_end().gap(GAP).child(before).child(field).child(after)
}

/// Lies between the field and the messages that go by behind it. A click is not for them, and the wheel only while all of
/// the text is in view.
fn over_messages(text: &Entity<TextareaState>) -> impl IntoElement {
    let text = text.clone();
    let covers = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
        window.insert_hitbox(bounds, HitboxBehavior::BlockMouseExceptScroll);
        let text = text.read(cx);
        let shown = text.input_bounds();
        if text.content_height_f64() > shown.size.height.to_f64() {
            window.insert_hitbox(shown, HitboxBehavior::BlockMouse);
        }
    };
    canvas(covers, |_, (), _, _| {}).absolute().inset_0()
}

/// The glass that a field for a message is on. `there` is how much of it there is, from 0 to 1, for where the field stands
/// on something that is a field already.
pub fn writing_field(there: f32, cx: &App) -> Div {
    let radius = writing_height(&cx.style()) / 2.;
    let ground = div().absolute().inset_0().opacity(there).child(capsule(radius));
    div().relative().flex().flex_col().rounded(radius).child(ground)
}

/// What somebody writes, in the field. A single line is in the middle of it.
pub fn writing_line(text: impl IntoElement, style: &Style) -> Div {
    div().flex_1().min_w_0().min_h(writing_height(style)).flex().flex_col().justify_center().child(text)
}

/// A round button beside the field, on the same glass. `tool` is a [`Button`](crate::Button) with only an icon, or a menu
/// that opens from one.
pub fn writing_tool(tool: impl IntoElement + 'static, there: f32, cx: &App) -> Posed {
    let height = writing_height(&cx.style());
    let ground = div().absolute().inset_0().opacity(there).child(capsule(height / 2.));
    let whole = div().relative().flex_none().size(height).occlude().child(ground);
    whole.child(div().relative().child(bare_tool(tool))).swells("writing-tool")
}

/// What the round button after the field does right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sends {
    /// Nobody has written anything.
    Nothing,
    Message,
    /// What was written before, in other words.
    Change,
    /// The message is complete and goes when its files are there.
    Soon,
    /// It records a voice message instead, because nobody has written anything.
    Voice,
    /// It stops who is answering.
    Stop,
}

impl Sends {
    fn name(self) -> &'static str {
        match self {
            Self::Voice => "Record voice message",
            Self::Stop => "Stop",
            Self::Change => "Save",
            Self::Nothing | Self::Message | Self::Soon => "Send",
        }
    }

    fn is_lit(self) -> bool {
        !matches!(self, Self::Nothing | Self::Voice)
    }
}

/// The round button after the field. It lights up as soon as there is something to send.
#[derive(IntoElement)]
pub struct SendButton {
    sends: Sends,
    there: f32,
    on_click: Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>,
}

impl SendButton {
    pub fn new(sends: Sends, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        Self { sends, there: 1., on_click: Rc::new(on_click) }
    }

    /// How much of its glass is there, see [`writing_field`].
    pub fn there(mut self, there: f32) -> Self {
        self.there = there;
        self
    }
}

impl RenderOnce for SendButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { sends, there, on_click } = self;
        let style = cx.style();
        let c = &style.colors;
        let height = writing_height(&style);
        let mut glides = |id, is_on| transition(id, if is_on { 1.0_f32 } else { 0. }, TINT.transition(), window, cx);
        let (lit, stops) = (glides("send-lit", sends.is_lit()), glides("send-stops", sends == Sends::Stop));
        let color = match sends {
            Sends::Nothing => c.text_disabled,
            Sends::Voice => c.text,
            _ => c.on_accent,
        };
        let sign = match sends {
            Sends::Soon => progress_ring_on("leaves-soon", px(18.), c.on_accent).into_any_element(),
            Sends::Voice => Icon::Named("microphone").size(px(18.)).text_color(color).into_any_element(),
            Sends::Change => Icon::Check.size(px(17.)).text_color(color).into_any_element(),
            Sends::Nothing | Sends::Message | Sends::Stop => {
                Icon::Up.size(px(17.)).text_color(color).into_any_element()
            }
        };
        let name: SharedString = sends.name().into();
        let whole = || div().absolute().inset_0().rounded_full();
        let middle = || whole().flex().items_center().justify_center();
        div()
            .id("send")
            .role(Role::Button)
            .aria_label(name.clone())
            .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
            .relative()
            .flex_none()
            .size(height)
            .rounded_full()
            .occlude()
            .child(whole().opacity(there).child(capsule(height / 2.)))
            .child(whole().opacity(lit).bg(c.accent))
            .when(!matches!(sends, Sends::Nothing | Sends::Soon), |this| {
                let (over, pressed) = match sends.is_lit() {
                    true => (gpui_kit::white().opacity(0.12), gpui_kit::black().opacity(0.14)),
                    false => (c.subtle_hover, c.subtle_pressed),
                };
                let light = whole().opacity(0.).bg(over).group_hover("send", |this| this.opacity(1.));
                this.group("send")
                    .child(light.id("light").group_active("send", |this| this.opacity(1.).bg(pressed)))
                    .on_click(move |event, window, cx| {
                        cx.stop_propagation();
                        on_click(event, window, cx);
                    })
            })
            .child(middle().opacity(1. - stops).child(sign))
            .child(middle().opacity(stops).child(div().size(px(11.)).rounded(px(3.)).bg(c.on_accent)))
            .swells("send-glass")
    }
}
