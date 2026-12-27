//! What somebody sets up once for their email, on the page of Mail under Settings: the mailboxes, rules, subscriptions,
//! templates and automatic replies.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, AnyView, App, ClickEvent, Context, Div, Entity, SharedString, Window, div, px};
use hub_app::{Part, Section, Seen, go_to_and, go_to_part, keep_in};
use hub_client::protocol::{Audience, mail::MailboxState};
use hub_ui::{Button, Card, Icon, Segmented, empty_page, intro, leads_to, motion::Appears, page, row};

use crate::{
    ENVELOPE, MAIL,
    away::Replies,
    mailbox::{add_mailbox, look_at_mailbox},
    page::MailPage,
    post::Post,
    rules::Rules,
    subscriptions::Subscriptions,
    templates::Templates,
};

pub const MAIL_SETTINGS: Section =
    Section::new("mail-settings", "Mail", ENVELOPE, |window, cx| Settings::of(window, cx).into())
        .seen(Seen::By(Audience::Private, &[(Icon::Edit, "Only you can change these settings.")]))
        .setting()
        .parts(&[
            Part::of(Topic::Mailboxes.name(), ENVELOPE)
                .also("add gmail, add outlook, add email account, signature, signatur")
                .entered(|window, cx| Settings::enter(Topic::Mailboxes, window, cx)),
            Part::of(Topic::Rules.name(), Icon::Named("filter"))
                .also("block sender, spam, junk, filter emails, sort emails")
                .entered(|window, cx| Settings::enter(Topic::Rules, window, cx)),
            Part::of(Topic::Subscriptions.name(), ENVELOPE)
                .also("unsubscribe, newsletters, too many emails, ads, nyhetsbrev, reklame")
                .entered(|window, cx| Settings::enter(Topic::Subscriptions, window, cx)),
            Part::of(Topic::Templates.name(), Icon::Notes)
                .entered(|window, cx| Settings::enter(Topic::Templates, window, cx)),
            Part::of(Topic::Replies.name(), ENVELOPE)
                .also("vacation reply, out of office, on holiday, autosvar")
                .entered(|window, cx| Settings::enter(Topic::Replies, window, cx)),
        ]);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Topic {
    Mailboxes,
    Rules,
    Subscriptions,
    Templates,
    Replies,
}

impl Topic {
    const ALL: [Self; 5] = [Self::Mailboxes, Self::Rules, Self::Subscriptions, Self::Templates, Self::Replies];

    const fn name(self) -> &'static str {
        match self {
            Self::Mailboxes => "Mailboxes",
            Self::Rules => "Rules",
            Self::Subscriptions => "Subscriptions",
            Self::Templates => "Templates",
            Self::Replies => "Automatic replies",
        }
    }

    /// Opens it, from anywhere in the app.
    pub fn open(self, cx: &mut App) {
        go_to_part(MAIL_SETTINGS.id, self.name(), cx);
    }
}

/// What a part of the page is for, with what adds something to it at the other end.
pub fn head(words: impl Into<SharedString>, action: Option<Button>, cx: &App) -> Div {
    div().flex().items_center().gap(px(16.)).child(intro(words, cx).flex_1().min_w_0()).children(action)
}

pub struct Settings {
    topic: Topic,
    post: Entity<Post>,
    rules: Entity<Rules>,
    subscriptions: Entity<Subscriptions>,
    templates: Entity<Templates>,
    replies: Entity<Replies>,
}

impl Settings {
    fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, Self::new)
    }

    fn enter(topic: Topic, window: &mut Window, cx: &mut App) {
        Self::of(window, cx).update(cx, |this, cx| this.show(topic, cx));
    }

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subscriptions = cx.new(Subscriptions::new);
        cx.subscribe(&subscriptions, |_, _, found: &SharedString, cx| {
            let words = found.clone();
            let find = move |window: &mut Window, cx: &mut App| {
                MailPage::of(window, cx).update(cx, |page, cx| page.look_for(words, window, cx));
            };
            go_to_and(MAIL.id, find, cx);
        })
        .detach();
        let post = Post::of(cx);
        cx.observe(&post, |_, _, cx| cx.notify()).detach();
        Self {
            topic: Topic::Mailboxes,
            post,
            rules: cx.new(Rules::new),
            subscriptions,
            templates: cx.new(Templates::new),
            replies: cx.new(|cx| Replies::new(window, cx)),
        }
    }

    fn show(&mut self, topic: Topic, cx: &mut Context<Self>) {
        self.topic = topic;
        cx.notify();
    }

    fn mailboxes(&self, cx: &Context<Self>) -> AnyElement {
        let add =
            || Button::new("add", "Add mailbox").icon(Icon::Add).on_click(|_, window, cx| add_mailbox(window, cx));
        self.post.read(cx).mailboxes.show(cx, |all| {
            if all.is_empty() {
                let words = "Add your email account to read and write your email here.";
                let empty = empty_page(ENVELOPE, "No mailboxes", words, cx);
                return empty.child(div().mt(px(16.)).child(add())).into_any_element();
            }
            let rows = all.iter().enumerate().map(|(index, mailbox)| {
                let id = mailbox.id;
                let front = hub_accounts_ui::service_tile(&mailbox.service, px(20.), cx);
                let words = match &mailbox.state {
                    MailboxState::SignIn { .. } => "Sign in again to continue syncing",
                    MailboxState::Trouble { .. } => "Can't sync right now",
                    MailboxState::Current | MailboxState::Fetching { .. } => &mailbox.service.name,
                };
                let address = mailbox.address.clone();
                let line = row(front, address.clone(), words.to_owned(), vec![], index == 0, cx);
                let open = move |_: &ClickEvent, window: &mut Window, cx: &mut App| look_at_mailbox(id, window, cx);
                leads_to(line, ("mailbox", index), address, open, cx)
            });
            let rows = Card::new().flush().children(rows.collect::<Vec<_>>());
            div().flex().flex_col().gap(px(12.)).child(rows).child(div().flex().child(add())).into_any_element()
        })
    }
}

impl Render for Settings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view: Option<AnyView> = match self.topic {
            Topic::Mailboxes => None,
            Topic::Rules => Some(self.rules.clone().into()),
            Topic::Subscriptions => Some(self.subscriptions.clone().into()),
            Topic::Templates => Some(self.templates.clone().into()),
            Topic::Replies => Some(self.replies.clone().into()),
        };
        let view = view.map_or_else(|| self.mailboxes(cx), IntoElement::into_any_element);
        let names = Topic::ALL.map(|topic| topic.name().into()).into();
        let here = Topic::ALL.iter().position(|topic| *topic == self.topic).unwrap_or(0);
        let this = cx.weak_entity();
        let topics = Segmented::of("mail-topics", names, here, move |index, _, cx| {
            let _ = this.update(cx, |this, cx| this.show(Topic::ALL[index], cx));
        });
        let body = div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(div().flex().child(topics))
            .child(div().child(view).appears(self.topic.name()));
        page("mail-settings", "Mail", "Your mailboxes, and what happens with email automatically.", body, cx)
    }
}
