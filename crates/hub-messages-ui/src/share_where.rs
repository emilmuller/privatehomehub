//! A button to share where somebody is: first with which chat, and then for how long.

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, Context, Entity, Role, SharedString, Window, div, px};
use hub_ui::{ActiveStyle, Button, Icon, Scrolls, StyledText, flyout};
use uuid::Uuid;

use crate::{
    chats::Chats,
    faces::face,
    how_long::{Done, HowLong, To},
};

const WIDTH: f32 = 300.;

pub struct ShareWhere {
    chats: Entity<Chats>,
    is_open: bool,
    /// The question after the chat is picked.
    asks: Option<Entity<HowLong>>,
}

impl ShareWhere {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let chats = Chats::of(cx);
        cx.observe(&chats, |_, _, cx| cx.notify()).detach();
        Self { chats, is_open: false, asks: None }
    }

    fn open(&mut self, is_open: bool, cx: &mut Context<Self>) {
        (self.is_open, self.asks) = (is_open, None);
        cx.notify();
    }

    fn pick(&mut self, chat: Uuid, cx: &mut Context<Self>) {
        let chats = self.chats.clone();
        let asks = cx.new(|cx| HowLong::new(To::Chat(chat), None, chats, cx));
        cx.subscribe(&asks, |this, _, Done, cx| this.open(false, cx)).detach();
        self.asks = Some(asks);
        cx.notify();
    }

    fn list(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let known: Vec<_> = self.chats.read(cx).view().chats.iter().filter(|chat| !chat.gone).cloned().collect();
        let words = if known.is_empty() { "Start a chat first." } else { "Choose who can see it." };
        let lines = known.into_iter().map(|chat| {
            let id = chat.id;
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(chat.title.clone())
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(8.))
                .py(px(5.))
                .rounded(style.metrics.control_radius)
                .hover(|this| this.bg(c.subtle_hover))
                .on_click(cx.listener(move |this, _, _, cx| this.pick(id, cx)))
                .child(face(&chat, px(28.), cx))
                .child(
                    div().flex_1().min_w_0().truncate().text_body(&style).child(SharedString::from(chat.title.clone())),
                )
        });
        let lines: Vec<_> = lines.collect();
        div()
            .w(px(WIDTH))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .child(div().text_strong(&style).child("Share live location"))
                    .child(div().text_caption(&style).child(words)),
            )
            .child(div().id("share-with").max_h(px(320.)).scrolls().mx(px(-8.)).children(lines))
            .into_any_element()
    }
}

impl Render for ShareWhere {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        let button = Button::new("share-my-location", "Share location").icon(Icon::Named("place"));
        let button = button.folds().opens_menu().in_toolbar();
        flyout(
            "share-my-location-flyout",
            button,
            Anchor::TopRight,
            move |_, cx| {
                this.update(cx, |this, cx| match &this.asks {
                    Some(asks) => asks.clone().into_any_element(),
                    None => this.list(cx),
                })
            },
            cx,
        )
        .open(self.is_open)
        .on_open_change(cx.listener(|this, is_open: &bool, _, cx| this.open(*is_open, cx)))
    }
}
