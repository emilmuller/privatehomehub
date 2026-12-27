//! The screens for mail. Everything in them belongs to whoever is signed in.
//!
//! - [`post`] is what the app knows whatever window is open: the mailboxes, how much is new, and what is being written.
//! - [`page`] is the whole page, with the [`shelf`](page) somebody looks at. [`lines`] draws the conversations on it.
//! - [`reading`] is one conversation, and [`composer`] where people write. [`attachments`] is the window with what came
//!   with it.
//! - [`mailbox`] is what people choose about each, and [`access`] says how much of it the assistant gets.
//! - [`who`] is about the people behind the addresses.
//! - [`words`] has everything that is only about words, so that it can be tested without a window.

mod access;
mod activity;
mod assistant;
mod attachments;
mod automatic;
mod away;
mod composer;
mod designed;
mod ideas;
mod invitation;
mod keys;
mod labels;
mod leaving;
mod lines;
mod links;
mod looks;
mod mailbox;
mod overview;
mod page;
mod post;
mod reading;
mod receivers;
mod rules;
mod settings;
mod signs;
mod subscriptions;
mod templates;
mod who;

use std::rc::Rc;

use gpui_kit::{App, prelude::*};
use hub_accounts_ui::offer_part;
use hub_app::{
    Account, Create, Handed, HandedKind, Handles, Section, Seen, Taker, Whose, did_not_work, go_to_and, offer_access,
    offer_standing, online,
};
use hub_client::protocol::{
    Audience,
    accounts::Part,
    mail::{Party, Place},
};
use hub_ui::Icon;
pub use hub_views::mail::Email;
pub use settings::MAIL_SETTINGS;
use uuid::Uuid;

const ENVELOPE: Icon = Icon::Named("mail");
const INBOX: Icon = Icon::Named("inbox");
const ENVELOPE_OPEN: Icon = Icon::Named("mail-open");

pub const MAIL: Section = Section::new("mail", "Mail", ENVELOPE, |window, cx| page::MailPage::of(window, cx).into())
    .seen(Seen::By(
        Audience::Private,
        &[
            (Icon::Assistant, "Only your assistant can read it, and only you can give it instructions for it."),
            (Icon::Edit, "Only you can send email from your address."),
        ],
    ))
    .about("All your email in one place")
    .also("email, inbox, gmail, outlook, epost, e-post")
    .things(attachments::thing)
    .size(1320., 840.)
    .starts(|cx| {
        drop(post::Post::of(cx));
        offer_access(MAIL.id, Whose::Mine, |cx| cx.new(access::Mailboxes::new).into(), cx);
        offer_part(Part::Mail, mailbox::MailboxSettings::new, cx);
        offer_standing(rules::STANDING, cx);
    })
    .opens(|thing, _| {
        let mail = thing.is("mail", "mail")?;
        Some(Rc::new(move |_, cx| show_thread(mail, cx)))
    })
    .takes(|_, cx| {
        if !post::Post::of(cx).read(cx).has_mailboxes() {
            return vec![];
        }
        let write = |files, cx: &mut App| write_mail(Email { files, ..Email::default() }, cx);
        vec![Taker::new(ENVELOPE, "New email", "As attachments", write)]
    })
    .handles(HANDLES)
    .creates(
        Create::of("New email", |window, cx| {
            page::MailPage::of(window, cx).update(cx, |page, cx| page.write_new(window, cx));
        })
        .also("write mail, send email, compose, skriv epost, ny epost"),
    );

/// Shows a conversation, wherever somebody is in the app.
pub fn show_thread(thread: Uuid, cx: &mut App) {
    let show = move |window: &mut gpui_kit::Window, cx: &mut App| {
        page::MailPage::of(window, cx).update(cx, |page, cx| page.show_alone(thread, window, cx));
    };
    go_to_and(MAIL.id, show, cx);
}

/// Shows the conversations of one place in all mailboxes, wherever somebody is in the app.
pub fn show_place(place: Place, cx: &mut App) {
    let show = move |window: &mut gpui_kit::Window, cx: &mut App| {
        page::MailPage::of(window, cx).update(cx, |page, cx| page.go_to(page::Here::In(place), None, window, cx));
    };
    go_to_and(MAIL.id, show, cx);
}

/// Shows an email that is not sent, wherever somebody is in the app: to go on with it, or to see why it is still here.
pub fn open_draft(draft: Uuid, cx: &mut App) {
    let session = Account::session(cx);
    let answer = online(cx, async move { session.mail_draft(draft).await });
    cx.spawn(async move |cx| {
        let answer = answer.await;
        cx.update(|cx| match answer {
            Ok(draft) => {
                let show = move |window: &mut gpui_kit::Window, cx: &mut App| {
                    page::MailPage::of(window, cx).update(cx, |page, cx| page.go_to_draft(draft, window, cx));
                };
                go_to_and(MAIL.id, show, cx);
            }
            Err(error) => did_not_work("Couldn't open the draft.", &error, cx),
        });
    })
    .detach();
}

/// Begins an email to somebody, from anywhere in the app. Without a mailbox here, the mail program of this computer does.
pub fn write_mail_to(to: Party, cx: &mut App) {
    if !post::Post::of(cx).read(cx).has_mailboxes() {
        return cx.open_url(&format!("mailto:{}", to.address));
    }
    write_mail(Email { to: vec![to], ..Email::default() }, cx);
}

const HANDLES: &[Handles] = &[Handles {
    kinds: &[HandedKind::Link("mailto")],
    icon: ENVELOPE,
    name: "Email links",
    about: "Starts a new email in Mail",
    open: |handed, cx| {
        let Handed::Link(link) = handed else { return };
        write_mail(Email::from_link(&link).unwrap_or_default(), cx);
    },
    is_ready: |cx| post::Post::of(cx).read(cx).has_mailboxes(),
}];

/// Begins an email with whatever is known of it, from anywhere in the app. Whoever writes reads it over and sends it.
pub fn write_mail(email: Email, cx: &mut App) {
    let write = move |window: &mut gpui_kit::Window, cx: &mut App| {
        page::MailPage::of(window, cx).update(cx, |page, cx| page.begin(email, window, cx));
    };
    go_to_and(MAIL.id, write, cx);
}
