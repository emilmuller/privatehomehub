//! The websites that the person is signed in to for the assistant, in the settings.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, SharedString, Subscription, Window, div, px};
use hub_app::{
    Account, Loaded, failure, online,
    words::{ago, capital},
};
use hub_client::protocol::ai::{AiEvent, Website};
use hub_ui::{ActiveStyle, Button, Card, Field, Icon, Kind, Notice, Tone, heading, row};
use uuid::Uuid;

use crate::{assistant::Assistant, take_over};

pub struct Websites {
    all: Loaded<Vec<Website>>,
    new: Entity<InputState>,
    trouble: Option<SharedString>,
    _typing: Subscription,
}

impl Websites {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let new = cx.new(|cx| InputState::new(window, cx).placeholder("example.com"));
        let typing = cx.subscribe_in(&new, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.add(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        let mut this = Self { all: Loaded::Loading, new, trouble: None, _typing: typing };
        this.load(cx);
        let listening = Assistant::listening(cx);
        cx.subscribe(&listening, |this, _, event, cx| {
            if matches!(event, AiEvent::Reload | AiEvent::WebsitesChanged) {
                this.load(cx);
            }
        })
        .detach();
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        Loaded::fetch(cx, |this: &mut Self| &mut this.all, async move { ai.websites().await });
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let address = self.new.read(cx).value().trim().to_owned();
        if address.is_empty() {
            return;
        }
        self.trouble = None;
        self.new.update(cx, |state, cx| state.set_value("", window, cx));
        take_over::sign_in(&address, None, window, cx);
    }

    fn remove(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if let Loaded::Ready(all) = &mut self.all {
            all.retain(|website| website.id != id);
        }
        self.trouble = None;
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { ai.forget_website(id).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                if let Err(error) = answer {
                    this.trouble = Some(failure(&error, cx));
                    this.load(cx);
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn list(&self, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let is_empty = self.new.read(cx).value().trim().is_empty();
        let field = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .pl(px(20.))
            .pr(px(12.))
            .py(px(12.))
            .child(div().flex_1().min_w_0().child(Field::new(&self.new, "Website address").bare()))
            .child(
                Button::new("add-website", "Sign in")
                    .needs(is_empty.then_some("Enter the address of a website"))
                    .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
            );
        self.all.show(cx, |all| {
            let rows = all.iter().enumerate().map(|(index, website)| {
                let (id, shown) = (website.id, website.clone());
                let used = website.used_at.map(|at| format!("Last used {}", ago(at)));
                let signed_in = website.signed_in_at.map(|at| format!("Signed in {}", ago(at)));
                let about = used.or(signed_in).map(|words| capital(&words)).unwrap_or_default();
                let open = Button::new(("open", index), "Open").on_click(move |_, window, cx| {
                    take_over::open(&shown, window, cx);
                });
                let remove = Button::new(("remove", index), "Sign out")
                    .kind(Kind::Subtle)
                    .on_click(cx.listener(move |this, _, _, cx| this.remove(id, cx)));
                let front = Icon::Globe.size(px(20.)).text_color(c.accent_text);
                let actions = vec![open.into_any_element(), remove.into_any_element()];
                row(front, website.site.clone(), about, actions, index == 0, cx)
            });
            let rows: Vec<_> = rows.collect();
            let has_some = !rows.is_empty();
            Card::new()
                .flush()
                .children(rows)
                .child(div().when(has_some, |this| this.border_t_1().border_color(c.divider)).child(field))
                .into_any_element()
        })
    }
}

impl Render for Websites {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let about = "Your assistant can use these websites as you, for example to order groceries or book an \
                     appointment. You sign in yourself, and your assistant never sees your password. Nobody else at \
                     home can use your sign-ins. It asks before it orders, pays, sends or deletes anything.";
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Caution, "Couldn't sign out").text(words));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(heading("Signed-in websites", about, cx))
            .children(trouble)
            .child(self.list(cx))
    }
}
