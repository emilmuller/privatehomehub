//! The screens for mail. Everything in them belongs to whoever is signed in.
//!
//! - [`post`] is what the app knows whatever window is open: the mailboxes, how much is new, and what is being written.
//! - [`page`] is the whole page, with the [`shelf`](page) somebody looks at. [`lines`] draws the conversations on it.
//! - [`reading`] is one conversation, and [`composer`] where people write.
//! - [`connect`] lets the hub into a mailbox, and [`access`] says how much of it the assistant gets.
//! - [`words`] has everything that is only about words, so that it can be tested without a window.

mod access;
mod composer;
mod connect;
mod lines;
mod page;
mod post;
mod reading;
mod receivers;
mod words;

use std::rc::Rc;

use gpui_kit::{App, Task, prelude::*};
use hub_app::{Account, Hit, Section, go_to_and, offer_access, online};
use hub_client::protocol::mail::FindThreads;
use hub_ui::Icon;
use uuid::Uuid;

const ENVELOPE: Icon = Icon::Named("mail");

pub const MAIL: Section = Section::new("mail", "Mail", ENVELOPE, |window, cx| page::MailPage::of(window, cx).into())
    .about("All your email in one place")
    .size(1320., 840.)
    .starts(|cx| {
        drop(post::Post::of(cx));
        offer_access(MAIL.id, |cx| cx.new(access::AccessRow::new).into(), cx);
    })
    .finds(find)
    .creates("New email", |window, cx| {
        page::MailPage::of(window, cx).update(cx, |page, cx| page.write_new(window, cx));
    });

/// Shows a conversation, wherever somebody is in the app.
pub fn show_thread(thread: Uuid, cx: &mut App) {
    let show = move |window: &mut gpui_kit::Window, cx: &mut App| {
        page::MailPage::of(window, cx).update(cx, |page, cx| page.show_alone(thread, window, cx));
    };
    go_to_and(MAIL.id, show, cx);
}

fn find(words: &str, cx: &mut App) -> Task<Vec<Hit>> {
    let session = Account::session(cx);
    let find = FindThreads { words: words.to_owned(), ..Default::default() };
    let answer = online(cx, async move { session.mail_threads(&find).await });
    cx.spawn(async move |_| {
        let Ok(found) = answer.await else { return Vec::new() };
        let hits = found.threads.into_iter().take(5).map(|line| {
            let id = line.id;
            Hit {
                icon: ENVELOPE,
                color: None,
                title: words::subject(&line.subject),
                note: words::people(&line.people, &[]).into(),
                open: Rc::new(move |_, cx| show_thread(id, cx)),
            }
        });
        hits.collect()
    })
}
