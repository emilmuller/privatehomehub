use std::{collections::HashSet, rc::Rc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClipboardItem, Context, SharedString, Window, div, px};
use hub_app::{Account, Loaded, failure, online, words::until};
use hub_client::protocol::homes::{HomeInvitation, Homes, OtherHome};
use hub_ui::{
    ActiveStyle, Button, Copyable, Icon, Notice, StyledText, Tone, close_dialog, dialog_buttons, open_dialog, smooth,
};
use uuid::Uuid;

use crate::{
    TOPICS,
    look::{COMPARE, heading, numbers, sign, who_is_found},
};

/// Makes an invitation, and stays until somebody uses it or whoever made it has better things to do.
pub struct Invite {
    homes: Loaded<Homes>,
    /// Homes that were there before.
    before: HashSet<Uuid>,
    decides_for: Vec<Uuid>,
    found: HashSet<Uuid>,
    invitation: Option<HomeInvitation>,
    is_busy: bool,
    was_copied: bool,
    trouble: Option<SharedString>,
}

impl Invite {
    pub fn open(homes: Homes, window: &mut Window, cx: &mut App) {
        let make = move |_: &mut Window, cx: &mut App| {
            cx.new(|cx| {
                Loaded::follow(
                    cx,
                    TOPICS,
                    |this: &mut Self| &mut this.homes,
                    |session| async move { session.homes().await },
                );
                let me = cx.global::<Account>().me.person.id;
                Self {
                    before: homes.homes.iter().map(|home| home.id).collect(),
                    decides_for: homes.decides_for.clone(),
                    homes: Loaded::Ready(homes),
                    found: [me].into(),
                    invitation: None,
                    is_busy: false,
                    was_copied: false,
                    trouble: None,
                }
            })
        };
        open_dialog("Invite a home", px(520.), make, window, cx);
    }

    fn make(&mut self, cx: &mut Context<Self>) {
        if self.is_busy {
            return;
        }
        (self.is_busy, self.trouble) = (true, None);
        let (session, find) = (Account::session(cx), self.found.iter().copied().collect());
        let call = online(cx, async move { session.invite_home(find).await });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                this.is_busy = false;
                match answer {
                    Ok(invitation) => this.invitation = Some(invitation),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn copy(&mut self, message: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(message));
        self.was_copied = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            this.update(cx, |this, cx| {
                this.was_copied = false;
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// The home that has used the invitation.
    fn came(&self) -> Option<&OtherHome> {
        let (homes, invitation) = (self.homes.ready()?, self.invitation.as_ref()?);
        let is_open = homes.invitations.iter().any(|open| open.id == invitation.id);
        homes.homes.iter().find(|home| !is_open && !self.before.contains(&home.id))
    }

    fn ask(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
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
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(
                div().text_body(&style).text_color(style.colors.text_secondary).child(
                    "You get a message to send to your friends. As soon as they use it, your homes are connected.",
                ),
            )
            .child(heading(
                "Who can be found from there?",
                "They see the name and the picture, and nothing else. Everybody can change that later.",
                cx,
            ))
            .child(who_is_found(&self.decides_for, &self.found, false, Rc::new(choose), cx))
            .child(
                Notice::new(Tone::Info, "Connected homes reach your hub over the internet").text(
                    "What you send each other is sealed, and nobody on the way can read it. The way is closed again when the last connection ends.",
                ),
            )
            .child(dialog_buttons(
                Button::new("make", "Make an invitation")
                    .primary()
                    .busy(self.is_busy)
                    .on_click(cx.listener(|this, _, _, cx| this.make(cx))),
                Button::new("cancel", "Cancel").on_click(|_, window, cx| close_dialog(window, cx)),
                None,
                cx,
            ))
            .into_any_element()
    }

    fn send(&self, invitation: &HomeInvitation, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let message = format!(
            "Let us connect our homes! Open Homes in Private Home Hub, choose “Use an invitation” and paste this message:\n\n{}",
            invitation.link
        );
        let copy = if self.was_copied {
            Button::new("copy", "Copied").icon(Icon::Check)
        } else {
            Button::new("copy", "Copy the message").icon(Icon::Copy)
        };
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(div().text_body(&style).child("Send this message to your friends, the way you usually write to them."))
            .child(
                div()
                    .rounded(style.metrics.control_radius + px(2.))
                    .bg(style.colors.subtle_hover)
                    .child(Copyable::new("link", "Only the link", invitation.link.clone())),
            )
            .child(
                div().text_caption(&style).text_color(style.colors.text_secondary).child(format!(
                    "It works once, until {}. Whoever uses it first is connected, so send it to nobody else. Leave your hub switched on until then.",
                    until(invitation.expires_at)
                )),
            )
            .child(dialog_buttons(
                copy.primary().on_click(cx.listener(move |this, _, _, cx| this.copy(message.clone(), cx))),
                Button::new("done", "Done").on_click(|_, window, cx| close_dialog(window, cx)),
                None,
                cx,
            ))
            .into_any_element()
    }
}

/// Two homes have found each other.
pub fn connected(home: &OtherHome, ours: &str, cx: &App) -> AnyElement {
    let style = cx.style();
    div()
        .flex()
        .flex_col()
        .gap(px(18.))
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(10.))
                .py(px(10.))
                .child(sign(&home.name, px(64.)))
                .child(div().text_title(&style).text_center().child(format!("{} and you are connected", home.name)))
                .child(
                    div()
                        .text_body(&style)
                        .text_center()
                        .text_color(style.colors.text_secondary)
                        .child("They see nothing but the people you chose, until somebody here shares something with them."),
                ),
        )
        .child(numbers(&home.name, &home.number, ours, cx))
        .child(div().text_caption(&style).text_color(style.colors.text_secondary).child(COMPARE))
        .child(dialog_buttons(
            Button::new("done", "Done").primary().on_click(|_, window, cx| close_dialog(window, cx)),
            div(),
            None,
            cx,
        ))
        .into_any_element()
}

impl Render for Invite {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match (self.came(), &self.invitation) {
            (Some(home), _) => connected(home, self.homes.ready().map_or("", |homes| &homes.number), cx),
            (None, Some(invitation)) => self.send(&invitation.clone(), cx),
            (None, None) => self.ask(cx),
        };
        let trouble = self.trouble.clone().map(|words| div().pb(px(14.)).child(Notice::new(Tone::Critical, words)));
        div().flex().flex_col().child(smooth("trouble").children(trouble)).child(content)
    }
}
