//! How a mail leaves: in a moment, or at a time that somebody chose, and with a reminder if nobody answers.

use hub_app::moments;
use hub_views::moments::{to_hear_back, to_send};
use jiff::Timestamp;

use super::*;

impl Composer {
    pub fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.send_at(None, window, cx);
    }

    /// Says what is still missing, or nothing if it can leave.
    fn missing(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<SharedString> {
        let all = [&self.to, &self.cc, &self.bcc];
        for receivers in all {
            receivers.update(cx, |receivers, cx| receivers.take_typed(window, cx));
        }
        let left = all.iter().map(|one| one.read(cx).left(cx)).find(|left| !left.is_empty());
        match left {
            Some(left) => Some(format!("“{left}” isn't an email address.").into()),
            None if all.iter().all(|one| one.read(cx).chosen().is_empty()) => Some("Add a recipient.".into()),
            None if !self.coming.is_empty() => Some("A file is still uploading. Try again in a moment.".into()),
            None => None,
        }
    }

    fn send_at(&mut self, at: Option<Timestamp>, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_sending || self.is_writing {
            return;
        }
        self.trouble = self.missing(window, cx);
        if self.trouble.is_some() {
            return cx.notify();
        }
        self.is_sending = true;
        let words = match at {
            Some(at) => format!("Scheduled for {}", moments::until(at)),
            None => "Sending…".to_owned(),
        };
        let done = move |this: &mut Self, answer: Result<Draft, Error>, _: &mut Window, cx: &mut Context<Self>| {
            this.is_sending = false;
            match answer {
                Ok(draft) => {
                    let id = draft.id;
                    cx.emit(Done::Sent(id));
                    gone(words, async move |session| session.stop_mail(id).await.map(drop), cx);
                }
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
        };
        let send = SendDraft { version: None, at, remind_at: self.remind_at };
        self.work(async move |session, id| session.send_mail(id, &send).await, done, window, cx);
    }

    pub(super) fn send_later_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let now = moments::now();
        let moments = to_send(now);
        let options = moments::options("Send later", &moments, now);
        let this = cx.weak_entity();
        let button = Button::icon_only("send-later", Icon::Clock, "Send later");
        menu("send-later-menu", button, Anchor::BottomLeft, options, move |index, window, cx| {
            let this = this.clone();
            let then = move |at: Timestamp, window: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.send_at(Some(at), window, cx));
            };
            moments::picked(&moments, index, "Send later", "Schedule", then, window, cx);
        })
    }

    pub(super) fn remind_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let now = moments::now();
        let moments = to_hear_back(now);
        let options = moments::options("Remind me if no one replies", &moments, now);
        let this = cx.weak_entity();
        let button = Button::icon_only("remind", Icon::Bell, "Remind me if no one replies");
        menu("remind-menu", button, Anchor::BottomLeft, options, move |index, window, cx| {
            let this = this.clone();
            let then = move |at: Timestamp, _: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| {
                    this.remind_at = Some(at);
                    cx.notify();
                });
            };
            moments::picked(&moments, index, "Remind me if no one replies", "Set reminder", then, window, cx);
        })
    }

    /// What it says once there is a reminder.
    pub(super) fn reminder(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let style = cx.style();
        let c = &style.colors;
        let at = moments::said_of(self.remind_at?);
        let remove = Button::icon_only("no-reminder", Icon::Close, "Remove reminder").small().on_click(cx.listener(
            |this, _, _, cx| {
                this.remind_at = None;
                cx.notify();
            },
        ));
        let line = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(Icon::Bell.size(px(16.)).text_color(c.accent_text))
            .child(
                div().text_body(&style).text_color(c.text_secondary).child(format!("Reminder if no one replies: {at}")),
            )
            .child(remove);
        Some(line.into_any_element())
    }
}
