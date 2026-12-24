use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, FontWeight, SharedString, Window, div, px};
use hub_app::{About, Account, Loaded, Nudge, go_to, keep, nudge, on_change, online, set_badge};
use hub_client::protocol::mail::{
    Counts, DRAFTS, Draft, DraftState, FindNews, FindThreads, Kind, Mailbox, NewMail, Place, ThreadLine,
};
use hub_ui::{ActiveStyle, Avatar, StyledText, Tile, glance};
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
        Loaded::follow(
            cx,
            TOPICS,
            |this: &mut Self| &mut this.mailboxes,
            |session| async move { session.mailboxes().await },
        );
        on_change(cx, TOPICS, |this, cx| {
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
        let (session, find) = (Account::session(cx), FindNews { words: String::new(), after: self.newest });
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
        title: mail.from.called().to_owned().into(),
        words: words::subject(&mail.subject),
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

/// What Home says about it: what waits for an answer, or else what is new.
pub struct Glance {
    post: Entity<Post>,
    /// What waits for an answer, and what is new.
    lines: Loaded<[Vec<ThreadLine>; 2]>,
}

impl Glance {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let post = Post::of(cx);
        cx.observe(&post, |_, _, cx| cx.notify()).detach();
        Loaded::follow(
            cx,
            TOPICS,
            |this: &mut Self| &mut this.lines,
            |session| async move {
                let to_answer = FindThreads { place: Place::ToAnswer, ..Default::default() };
                let new = FindThreads { place: Place::Inbox(Some(Kind::ForYou)), unread: true, ..Default::default() };
                let (to_answer, new) = tokio::try_join!(session.mail_threads(&to_answer), session.mail_threads(&new))?;
                Ok([to_answer.threads, new.threads])
            },
        );
        Self { post, lines: Loaded::Loading }
    }
}

impl Render for Glance {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const SHOWN: usize = 2;
        let style = cx.style();
        let c = &style.colors;
        let mine = self.post.read(cx).addresses();
        let [to_answer, new] = self.lines.ready().cloned().unwrap_or_default();
        let (title, lines) = match to_answer.is_empty() {
            true if new.is_empty() => ("Mail", new),
            true => ("New mail for you", new),
            false => ("Waiting for your answer", to_answer),
        };
        let note = |title: &'static str, note: SharedString| {
            Tile::new("no-mail", title, |_, _, cx| go_to(MAIL.id, cx))
                .child(div().text_body(&style).child(title))
                .child(div().text_body(&style).text_color(c.text_secondary).truncate().child(note))
                .into_any_element()
        };
        let nothing = match &self.post.read(cx).mailboxes {
            Loaded::Ready(mailboxes) if mailboxes.is_empty() => {
                Some(note("Bring your mail home", "Your assistant sorts it for you".into()))
            }
            Loaded::Ready(_) if lines.is_empty() => Some(note("All done", "No mail waits for you".into())),
            Loaded::Failed(words) => Some(note("Your mail is not there", words.clone())),
            _ => None,
        };
        let tiles = lines.iter().take(SHOWN).map(|line| {
            let id = line.id;
            let who = words::people(&line.people, &mine);
            let subject = words::subject(&line.subject);
            Tile::new(("mail", id.as_u64_pair().1), format!("{who}. {subject}"), move |_, _, cx| show_thread(id, cx))
                .child(
                    div().flex().items_center().gap(px(12.)).child(Avatar::new(who.clone()).size(px(36.))).child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_body(&style)
                                    .when(line.unread, |this| this.font_weight(FontWeight::SEMIBOLD))
                                    .truncate()
                                    .child(who),
                            )
                            .child(
                                div()
                                    .text_body(&style)
                                    .text_color(c.text_secondary)
                                    .truncate()
                                    .child(line.gist.clone().map_or(subject, SharedString::from)),
                            ),
                    ),
                )
                .into_any_element()
        });
        let tiles: Vec<_> = tiles.chain(nothing).collect();
        glance(title, cx).children(tiles)
    }
}
