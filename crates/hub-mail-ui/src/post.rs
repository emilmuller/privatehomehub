use std::rc::Rc;

use gpui_kit::{App, Context, Entity};
use hub_app::{About, Account, Loaded, Nudge, Says, keep, nudge, on_change, online, set_badge};
use hub_client::protocol::mail::{Counts, DRAFTS, Draft, DraftState, FindNews, Kind, Mailbox, NewMail};
use uuid::Uuid;

use crate::{MAIL, show_thread, words};

/// What the app knows about the mail of whoever is signed in, whatever window is open. It says when something comes.
pub struct Post {
    pub mailboxes: Loaded<Vec<Mailbox>>,
    pub counts: Counts,
    /// What somebody is writing, the last one first.
    pub drafts: Vec<Draft>,
    /// The newest mail that was there the last time, so that only what comes after it is news.
    newest: Option<Uuid>,
    /// Somebody asks what is new at this moment, or has to ask again right after that.
    asks: bool,
    asks_again: bool,
}

const TOPICS: &[&str] = &[hub_client::protocol::mail::MAIL];

impl Post {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, Self::new)
    }

    fn new(cx: &mut Context<Self>) -> Self {
        Self::load_mailboxes(cx);
        on_change(cx, TOPICS, |this, cx| {
            Self::load_mailboxes(cx);
            this.count(cx);
            this.ask_for_news(cx);
        });
        on_change(cx, &[DRAFTS], |this, cx| this.load_drafts(cx));
        let mut this = Self {
            mailboxes: Loaded::Loading,
            counts: Counts::default(),
            drafts: Vec::new(),
            newest: None,
            asks: false,
            asks_again: false,
        };
        this.count(cx);
        this.load_drafts(cx);
        this.ask_for_news(cx);
        this
    }

    pub fn load_mailboxes(cx: &mut Context<Self>) {
        let session = Account::session(cx);
        Loaded::fetch(cx, |this: &mut Self| &mut this.mailboxes, async move { session.mailboxes().await });
    }

    fn count(&self, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let answer = online(cx, async move { session.mail_counts().await });
        cx.spawn(async move |this, cx| {
            let Ok(counts) = answer.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.counts = counts;
                // Newsletters can wait, and a number that never goes away says nothing.
                set_badge(MAIL.id, counts.for_you as usize, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn load_drafts(&self, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let answer = online(cx, async move { session.mail_drafts().await });
        cx.spawn(async move |this, cx| {
            let Ok(drafts) = answer.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.drafts = drafts;
                cx.notify();
            });
        })
        .detach();
    }

    fn ask_for_news(&mut self, cx: &mut Context<Self>) {
        self.asks_again = self.asks;
        if self.asks {
            return;
        }
        self.asks = true;
        let (session, find) = (Account::session(cx), FindNews { after: self.newest });
        let answer = online(cx, async move { session.mail_news(&find).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.asks = false;
                if let Ok(news) = answer {
                    this.newest = Some(news.newest);
                    for mail in news.mails.into_iter().filter(|mail| mail.unread && mail.kind == Kind::ForYou) {
                        tell(mail, cx);
                    }
                }
                if this.asks_again {
                    this.ask_for_news(cx);
                }
            });
        })
        .detach();
    }

    /// All addresses that mail comes to.
    pub fn addresses(&self) -> Vec<String> {
        self.mailboxes.ready().into_iter().flatten().map(|mailbox| mailbox.address.clone()).collect()
    }

    pub fn mailbox(&self, id: Uuid) -> Option<&Mailbox> {
        self.mailboxes.ready()?.iter().find(|mailbox| mailbox.id == id)
    }

    /// What somebody can still write, or has to look at because it could not be sent.
    pub fn open_drafts(&self) -> impl Iterator<Item = &Draft> {
        self.drafts.iter().filter(|draft| {
            matches!(draft.state, DraftState::Writing | DraftState::Failed { .. }) && says_something(draft)
        })
    }
}

fn tell(mail: NewMail, cx: &mut App) {
    let looks = cx
        .active_window()
        .is_some_and(|window| hub_app::shown_in(window.window_id(), cx).is_some_and(|shown| shown == MAIL.id));
    // They see it come.
    if looks {
        return;
    }
    let thread = mail.thread;
    let new = Nudge {
        id: format!("mail-{thread}").into(),
        about: About::Mail,
        says: Says::from(mail.from.called().to_owned(), words::subject(&mail.subject), "New mail"),
        open: Rc::new(move |cx| show_thread(thread, cx)),
        or: None,
    };
    nudge(new, cx);
}

/// Whether somebody wrote anything in it. The receivers and the subject of an answer are there by themselves.
fn says_something(draft: &Draft) -> bool {
    let content = &draft.content;
    let is_begun = draft.thread.is_none() && !(content.to.is_empty() && content.subject.trim().is_empty());
    is_begun || !content.text.trim().is_empty() || !draft.files.is_empty()
}
