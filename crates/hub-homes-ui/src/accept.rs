use std::{collections::HashSet, rc::Rc};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Focusable, SharedString, Window, div, px};
use hub_app::{Account, failure, online};
use hub_client::protocol::homes::{HomeLink, Homes, OtherHome};
use hub_ui::{
    Asked, Button, FORM_PICTURE, Field, FormGroup, Icon, Notice, Tone, close_dialog, dialog_buttons, form_item,
    home_sign, open_dialog, smooth,
};
use uuid::Uuid;

use crate::{
    invite::{connected, find_whom},
    look::who_is_found,
};

/// Uses an invitation that somebody from another home sent.
pub struct Accept {
    /// The number of this home.
    number: String,
    decides_for: Vec<Uuid>,
    found: HashSet<Uuid>,
    text: Entity<InputState>,
    link: Option<HomeLink>,
    is_busy: bool,
    trouble: Option<SharedString>,
    home: Option<OtherHome>,
}

impl Accept {
    pub fn open(homes: Homes, window: &mut Window, cx: &mut App) {
        // Most have copied it a moment ago.
        let copied = cx.read_from_clipboard().and_then(|item| item.text()).and_then(|text| text.parse().ok());
        let make = move |window: &mut Window, cx: &mut App| -> Asked {
            let view = cx.new(|cx| {
                let text = cx.new(|cx| InputState::new(window, cx).placeholder("homehub://home/..."));
                cx.subscribe_in(&text, window, |this: &mut Self, text, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => this.read(&text.read(cx).value(), cx),
                    InputEvent::PressEnter { .. } => this.connect(cx),
                    _ => {}
                })
                .detach();
                let me = cx.global::<Account>().me.person.id;
                Self {
                    number: homes.number,
                    decides_for: homes.decides_for,
                    found: [me].into(),
                    text,
                    link: copied,
                    is_busy: false,
                    trouble: None,
                    home: None,
                }
            });
            let focus = view.read(cx).text.focus_handle(cx);
            Asked::focused(view, focus)
        };
        open_dialog("Use an invitation", px(520.), make, window, cx);
    }

    fn read(&mut self, text: &str, cx: &mut Context<Self>) {
        self.link = text.parse().ok();
        // Nobody types it, so whatever is there now is all there will be.
        let is_wrong = self.link.is_none() && !text.trim().is_empty();
        self.trouble = is_wrong.then(|| "No invitation found. Copy the whole message and paste it again.".into());
        cx.notify();
    }

    /// It was the wrong one.
    fn forget(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.link, self.trouble) = (None, None);
        self.text.update(cx, |text, cx| {
            text.set_value("", window, cx);
            text.focus(window, cx);
        });
        cx.notify();
    }

    fn connect(&mut self, cx: &mut Context<Self>) {
        let Some(link) = self.link.as_ref().filter(|_| !self.is_busy) else { return };
        (self.is_busy, self.trouble) = (true, None);
        let (session, link, find) = (Account::session(cx), link.to_string(), self.found.iter().copied().collect());
        let call = online(cx, async move { session.connect_home(link, find).await });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                this.is_busy = false;
                match answer {
                    Ok(home) => this.home = Some(home),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }
}

impl Render for Accept {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(home) = &self.home {
            return connected(home, &self.number, cx);
        }
        let trouble = self.trouble.clone();
        let invitation = match &self.link {
            Some(link) => {
                let sign = home_sign(&link.name, FORM_PICTURE);
                let other = (!self.is_busy).then(|| {
                    Button::icon_only("other", Icon::Close, "Use a different invitation")
                        .on_click(cx.listener(|this, _, window, cx| this.forget(window, cx)))
                });
                let home = form_item(sign, link.name.clone(), "Wants to connect with your home", cx);
                FormGroup::new().child(home.children(other)).into_any_element()
            }
            None => Field::new(&self.text, "Invitation message")
                .hint("Paste the whole message here.")
                .error(trouble.clone())
                .into_any_element(),
        };
        let this = cx.weak_entity();
        let choose = move |person: Uuid, on: bool, _: &mut Window, cx: &mut App| {
            _ = this.update(cx, |this, cx| {
                if on {
                    this.found.insert(person);
                } else {
                    this.found.remove(&person);
                }
                cx.notify();
            });
        };
        let has_link = self.link.is_some();
        let finds = has_link.then(|| {
            let people = who_is_found(&self.decides_for, &self.found, false, Rc::new(choose), cx);
            div().pt(px(18.)).child(find_whom(people))
        });
        let trouble = trouble.filter(|_| has_link);
        div()
            .flex()
            .flex_col()
            .child(invitation)
            .child(smooth("finds").children(finds))
            .child(
                smooth("trouble")
                    .children(trouble.map(|words| div().pt(px(14.)).child(Notice::new(Tone::Critical, words)))),
            )
            .child(
                div().pt(px(18.)).child(dialog_buttons(
                    Button::new("connect", "Connect")
                        .primary()
                        .busy(self.is_busy)
                        .needs((!has_link).then_some("Paste an invitation link"))
                        .on_click(cx.listener(|this, _, _, cx| this.connect(cx))),
                    Button::new("cancel", "Cancel").on_click(|_, window, cx| close_dialog(window, cx)),
                    None,
                    cx,
                )),
            )
            .into_any_element()
    }
}
