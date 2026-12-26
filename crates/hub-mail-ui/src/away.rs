//! Automatic replies, for a vacation.

use gpui_kit::component::{
    date_picker::DatePickerState,
    input::{InputEvent, TextareaState},
};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, SharedString, Window, div, px};
use hub_accounts_ui::service_tile;
use hub_app::moments;
use hub_app::{Account, failure, online};
use hub_client::protocol::mail::{Away, Mailbox};
use hub_ui::{
    ActiveStyle, Button, Card, DateField, LongField, Notice, StyledText, Tone, date_state, on_off, smooth, switch,
};
use jiff::{Timestamp, ToSpan, tz::TimeZone};
use uuid::Uuid;

use crate::post::Post;

/// The automatic reply of each mailbox.
pub struct Replies {
    post: Entity<Post>,
    each: Vec<Entity<Reply>>,
}

impl Replies {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let post = Post::of(cx);
        cx.observe_in(&post, window, |this, _, window, cx| this.take(window, cx)).detach();
        let mut this = Self { post, each: vec![] };
        this.take(window, cx);
        this
    }

    fn take(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mailboxes = self.post.read(cx).mailboxes.ready().cloned().unwrap_or_default();
        self.each.retain(|one| mailboxes.iter().any(|mailbox| mailbox.id == one.read(cx).mailbox.id));
        for mailbox in mailboxes {
            match self.each.iter().find(|one| one.read(cx).mailbox.id == mailbox.id) {
                Some(known) => known.update(cx, |known, cx| known.hear(mailbox, window, cx)),
                None => self.each.push(cx.new(|cx| Reply::new(mailbox, window, cx))),
            }
        }
        cx.notify();
    }
}

impl Render for Replies {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let words = "Replies to people who write while you're away, at most once every 4 days per person. Newsletters \
                     and notifications never get a reply.";
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(div().text_body(&style).text_color(style.colors.text_secondary).child(words))
            .children(self.each.iter().cloned())
    }
}

struct Reply {
    mailbox: Mailbox,
    is_on: bool,
    from: Entity<DatePickerState>,
    until: Entity<DatePickerState>,
    text: Entity<TextareaState>,
    only_known: bool,
    /// Somebody changed something, and did not save it yet.
    is_changed: bool,
    busy: bool,
    trouble: Option<SharedString>,
}

impl Reply {
    fn new(mailbox: Mailbox, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let from = date_state(false, window, cx);
        let until = date_state(false, window, cx);
        let text = cx.new(|cx| {
            TextareaState::new(window, cx).placeholder("Such as: I'm on vacation until 3 January and will reply then.")
        });
        let mut this = Self {
            mailbox: mailbox.clone(),
            is_on: false,
            from,
            until,
            text,
            only_known: true,
            is_changed: false,
            busy: false,
            trouble: None,
        };
        this.put(&mailbox, window, cx);
        let changes = |this: &mut Self, cx: &mut Context<Self>| {
            this.is_changed = this.is_on;
            this.trouble = None;
            cx.notify();
        };
        cx.subscribe(&this.text, move |this, _, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                changes(this, cx);
            }
        })
        .detach();
        for date in [&this.from, &this.until] {
            cx.observe(date, move |this, _, cx| {
                // The field also says so while somebody only looks through its months.
                if this.differs(cx) {
                    changes(this, cx);
                }
            })
            .detach();
        }
        this
    }

    fn put(&mut self, mailbox: &Mailbox, window: &mut Window, cx: &mut Context<Self>) {
        let zone = TimeZone::system();
        let day = |at: Timestamp| zone.to_datetime(at).date();
        let away = mailbox.away.clone();
        self.is_on = away.is_some();
        self.only_known = away.as_ref().is_none_or(|away| away.only_known);
        let from = away.as_ref().map_or(moments::now().date(), |away| day(away.from));
        self.from.update(cx, |state, cx| state.set_date(from, window, cx));
        // It ends with a day, and people name that day and not the one after it.
        let until = away.as_ref().and_then(|away| away.until).map(|until| day(until - 1.second()));
        if let Some(until) = until {
            self.until.update(cx, |state, cx| state.set_date(until, window, cx));
        }
        if let Some(away) = away {
            self.text.update(cx, |state, cx| state.set_value(away.text, window, cx));
        }
    }

    /// It can be turned on elsewhere as well, or by the assistant.
    fn hear(&mut self, mailbox: Mailbox, window: &mut Window, cx: &mut Context<Self>) {
        if self.mailbox.away != mailbox.away && !self.is_changed && !self.busy {
            self.put(&mailbox, window, cx);
        }
        self.mailbox = mailbox;
        cx.notify();
    }

    fn away(&self, cx: &Context<Self>) -> Option<Away> {
        let zone = TimeZone::system();
        let from = self.from.read(cx).date().start()?;
        let from = zone.to_timestamp(from.at(0, 0, 0, 0)).ok()?;
        let until = self.until.read(cx).date().start().map(|day| day.saturating_add(1.day()));
        let until = until.and_then(|day| zone.to_timestamp(day.at(0, 0, 0, 0)).ok());
        let text = self.text.read(cx).value().trim().to_owned();
        Some(Away { from, until, text, only_known: self.only_known })
    }

    fn differs(&self, cx: &Context<Self>) -> bool {
        let day = |at: Timestamp| TimeZone::system().to_datetime(at).date();
        match (self.away(cx), &self.mailbox.away) {
            (Some(new), Some(old)) => day(new.from) != day(old.from) || new.until != old.until,
            _ => true,
        }
    }

    fn save(&mut self, away: Option<Away>, window: &mut Window, cx: &mut Context<Self>) {
        (self.busy, self.trouble) = (true, None);
        let (session, id): (_, Uuid) = (Account::session(cx), self.mailbox.id);
        let answer = online(cx, async move { session.set_mail_away(id, away.as_ref()).await });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match answer {
                    Ok(mailbox) => {
                        this.is_changed = false;
                        this.is_on = mailbox.away.is_some();
                        this.mailbox = mailbox;
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn turn(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.is_on = on;
        if on {
            // It begins with the button, once there is something to say.
            self.is_changed = true;
            self.text.update(cx, |text, cx| text.focus(window, cx));
        } else {
            self.is_changed = false;
            if self.mailbox.away.is_some() {
                self.save(None, window, cx);
            }
        }
        cx.notify();
    }
}

impl Render for Reply {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let this = cx.weak_entity();
        let turn = on_off("away", "Automatic reply", self.is_on, cx, move |on, window, cx| {
            let _ = this.update(cx, |this, cx| this.turn(on, window, cx));
        });
        let now = Timestamp::now();
        let state = match &self.mailbox.away {
            Some(away) if away.is_on(now) => "On",
            Some(away) if away.from > now => "Starts later",
            Some(_) => "Ended",
            None if self.is_on => "Not turned on yet",
            None => "Off",
        };
        let head = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(service_tile(&self.mailbox.service, px(24.), cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().text_strong(&style).child(self.mailbox.address.clone()))
                    .child(div().text_caption(&style).text_color(c.text_secondary).child(state)),
            )
            .child(turn);
        let form = self.is_on.then(|| {
            let is_empty = self.text.read(cx).value().trim().is_empty();
            let this = cx.weak_entity();
            let known = switch("only-known", "Only reply to people I know", self.only_known, cx, move |on, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.only_known = on;
                    this.is_changed = true;
                    cx.notify();
                });
            });
            let save = Button::new("save-away", if self.mailbox.away.is_some() { "Save" } else { "Turn on" })
                .primary()
                .busy(self.busy)
                .disabled(!self.is_changed)
                .needs(is_empty.then_some("Write a reply"))
                .on_click(cx.listener(|this, _, window, cx| {
                    let away = this.away(cx);
                    this.save(away, window, cx);
                }));
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .child(
                    div()
                        .flex()
                        .gap(px(12.))
                        .child(DateField::new(&self.from, "First day"))
                        .child(DateField::new(&self.until, "Last day").optional("Until you turn it off")),
                )
                .child(LongField::new(&self.text, "Message").height(px(120.)))
                .child(div().flex().items_center().justify_between().child(known).child(save))
        });
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, words));
        Card::new().child(
            div()
                .flex()
                .flex_col()
                .child(head)
                .child(smooth("away-form").children(form.map(|form| div().pt(px(16.)).child(form))))
                .child(smooth("away-trouble").children(trouble.map(|words| div().pt(px(16.)).child(words)))),
        )
    }
}
