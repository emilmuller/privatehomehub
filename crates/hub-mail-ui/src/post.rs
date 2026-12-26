use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    time::Duration,
};

use gpui_kit::{App, ClipboardItem, Context, Entity, Task};
use hub_app::{
    About, Account, Deed, Front, Live, LiveAbout, Loaded, Nudge, Says, did_not_work, end_live, gone, keep, line, nudge,
    on_change, online, online_aside, set_badge, show_live, shows_live, went_wrong, words::many,
};
use hub_client::protocol::{
    contacts::{CONTACTS, KNOWN},
    mail::{Change, Counts, DRAFTS, Draft, DraftState, FindNews, Kind, Label, MailAccess, Mailbox, NewMail, Template},
    notices::{Thing, ThingKind},
};
use hub_client::{Error, Session};
use hub_ui::Icon;
use hub_views::mail;
use jiff::{Timestamp, ToSpan};
use uuid::Uuid;

use crate::{MAIL, open_draft, show_thread};

/// What the app knows about the mail of whoever is signed in, whatever window is open. It says when something comes.
pub struct Post {
    pub mailboxes: Loaded<Vec<Mailbox>>,
    pub counts: Counts,
    /// By their names.
    pub labels: Vec<Label>,
    pub templates: Vec<Template>,
    /// What somebody is writing, the last one first.
    pub drafts: Vec<Draft>,
    /// Those that somebody deleted, and whether the hub knows. An answer from before that still has them.
    deleted: BTreeMap<Uuid, bool>,
    /// Which of the lists somebody asked for the drafts are from, so that an answer that took longer is not the newest.
    asked: u64,
    answered: u64,
    /// Those that the hub tries to send again and again. People hear of it once.
    late: BTreeSet<Uuid>,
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
            this.load_labels(cx);
            this.load_templates(cx);
            this.count(cx);
            this.ask_for_news(cx);
        });
        on_change(cx, &[DRAFTS, CONTACTS, KNOWN], |this, cx| this.load_drafts(cx));
        let mut this = Self {
            mailboxes: Loaded::Loading,
            counts: Counts::default(),
            labels: Vec::new(),
            templates: Vec::new(),
            drafts: Vec::new(),
            deleted: BTreeMap::new(),
            asked: 0,
            answered: 0,
            late: BTreeSet::new(),
            newest: None,
            asks: false,
            asks_again: false,
        };
        this.load_labels(cx);
        this.load_templates(cx);
        this.count(cx);
        this.load_drafts(cx);
        this.ask_for_news(cx);
        this
    }

    /// Whether there is anything to send from.
    pub fn has_mailboxes(&self) -> bool {
        self.mailboxes.ready().is_some_and(|mailboxes| !mailboxes.is_empty())
    }

    pub fn load_mailboxes(cx: &mut Context<Self>) {
        let session = Account::session(cx);
        Loaded::fetch(cx, |this: &mut Self| &mut this.mailboxes, async move { session.mailboxes().await });
    }

    /// Chooses how much the assistant may do with a mailbox. It shows at once, and not any more if that could not be saved.
    pub fn let_assistant(&mut self, id: Uuid, access: MailAccess, cx: &mut Context<Self>) -> Task<Result<(), Error>> {
        let mailbox = self.mailboxes.ready_mut().and_then(|all| all.iter_mut().find(|mailbox| mailbox.id == id));
        let Some(mailbox) = mailbox else { return Task::ready(Ok(())) };
        mailbox.details.access = access;
        let (session, details) = (Account::session(cx), mailbox.details.clone());
        cx.notify();
        let answer = online(cx, async move { session.change_mailbox(id, &details).await.map(drop) });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            if answer.is_err() {
                let _ = this.update(cx, |_, cx| Self::load_mailboxes(cx));
            }
            answer
        })
    }

    /// Asks the hub for something. A page that opens only waits for it the first time: later there is what was there before.
    fn ask<T: Send + 'static>(&self, cx: &App, call: impl Future<Output = T> + Send + 'static) -> Task<T> {
        if self.mailboxes.ready().is_some() { online_aside(cx, call) } else { online(cx, call) }
    }

    fn count(&self, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let answer = self.ask(cx, async move { session.mail_counts().await });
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

    fn load_labels(&self, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let answer = self.ask(cx, async move { session.mail_labels().await });
        cx.spawn(async move |this, cx| {
            let Ok(labels) = answer.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.labels = labels;
                cx.notify();
            });
        })
        .detach();
    }

    fn load_templates(&self, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let answer = self.ask(cx, async move { session.mail_templates().await });
        cx.spawn(async move |this, cx| {
            let Ok(templates) = answer.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.templates = templates;
                cx.notify();
            });
        })
        .detach();
    }

    /// Somebody made or changed it at this moment.
    pub fn take_label(&mut self, label: Label, cx: &mut Context<Self>) {
        self.labels.retain(|known| known.id != label.id);
        self.labels.push(label);
        self.labels.sort_by_key(|label| label.name.to_lowercase());
        cx.notify();
    }

    pub fn label(&self, id: Uuid) -> Option<&Label> {
        self.labels.iter().find(|label| label.id == id)
    }

    pub fn load_drafts(&mut self, cx: &mut Context<Self>) {
        self.asked += 1;
        let asked = self.asked;
        let session = Account::session(cx);
        let answer = self.ask(cx, async move { session.mail_drafts().await });
        // One that is there although the hub had deleted it by now is there because somebody took that back.
        let known: Vec<Uuid> = self.deleted.iter().filter(|(_, is_done)| **is_done).map(|(id, _)| *id).collect();
        cx.spawn(async move |this, cx| {
            let Ok(drafts) = answer.await else { return };
            let _ = this.update(cx, |this, cx| {
                if asked < this.answered {
                    return;
                }
                this.answered = asked;
                this.deleted.retain(|id, _| !known.contains(id));
                this.say_what_is_not_sent(&drafts, cx);
                this.drafts = drafts;
                this.drafts.retain(|draft| !this.deleted.contains_key(&draft.id));
                cx.notify();
            });
        })
        .detach();
    }

    /// Whoever sent something counts on it being out, and may be somewhere else in the app by now.
    fn say_what_is_not_sent(&mut self, now: &[Draft], cx: &mut App) {
        let is_leaving = |state: &DraftState| matches!(state, DraftState::Waiting { .. } | DraftState::Sending);
        let was_leaving =
            |draft: &&Draft| self.drafts.iter().any(|before| before.id == draft.id && is_leaving(&before.state));
        let mut late = BTreeSet::new();
        for draft in now {
            let is_known = self.late.contains(&draft.id);
            let (is_new, what, reason, then) = match &draft.state {
                DraftState::Failed { reason } => (true, "wasn't sent", reason, ""),
                DraftState::Waiting { problem: Some(reason), .. } => {
                    late.insert(draft.id);
                    (!is_known, "hasn't been sent yet", reason, " The hub retries automatically.")
                }
                DraftState::Sending if is_known => {
                    late.insert(draft.id);
                    continue;
                }
                _ => continue,
            };
            if is_new && was_leaving(&draft) {
                let id = draft.id;
                let words = format!("{} {what}. {}.{then}", mail::named(draft), reason.trim_end_matches('.'));
                went_wrong(words, move |cx| open_draft(id, cx), cx);
            }
        }
        self.late = late;
    }

    /// Deletes drafts, also those that wait for their time. Somebody can take that back.
    pub fn delete_drafts(&mut self, drafts: Vec<Uuid>, cx: &mut Context<Self>) {
        let words = match drafts.len() {
            0 => return,
            1 => "Draft deleted".to_owned(),
            count => format!("Deleted {}", many(count, "draft", "drafts")),
        };
        self.deleted.extend(drafts.iter().map(|id| (*id, false)));
        self.drafts.retain(|draft| !drafts.contains(&draft.id));
        cx.notify();
        let (session, all) = (Account::session(cx), drafts.clone());
        let answer = online(cx, async move {
            for id in all {
                match session.remove_mail_draft(id).await {
                    // Somebody deleted it on another device a moment ago.
                    Err(error) if error.is_not_found() => {}
                    answer => answer?,
                }
            }
            Ok(())
        });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| match answer {
                Ok(()) => {
                    this.deleted.extend(drafts.iter().map(|id| (*id, true)));
                    let back = async move |session: Session| {
                        for id in drafts {
                            session.restore_mail_draft(id).await?;
                        }
                        Ok(())
                    };
                    gone(words, back, cx);
                }
                Err(error) => {
                    this.deleted.retain(|id, _| !drafts.contains(id));
                    did_not_work("Couldn't delete the draft.", &error, cx);
                    this.load_drafts(cx);
                }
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
        let answer = self.ask(cx, async move { session.mail_news(&find).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.asks = false;
                if let Ok(news) = answer {
                    this.newest = Some(news.newest);
                    for mail in news.mails.into_iter().filter(|mail| mail.unread) {
                        match &mail.code {
                            Some(code) if shows_live(LiveAbout::Codes, cx) => show_code(code, &mail, cx),
                            // The assistant decides whether they hear of it.
                            _ if mail.kind == Kind::ForYou && !mail.is_handled => tell(mail, cx),
                            _ => {}
                        }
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

    /// Those that go out at a time that somebody chose, or once the hub gets through to the service, the next one first.
    pub fn scheduled(&self) -> Vec<(Timestamp, &Draft)> {
        // The others are only given a moment to change one's mind.
        let soon = Timestamp::now() + 30.seconds();
        let all = self.drafts.iter().filter_map(|draft| match draft.state {
            DraftState::Waiting { until, ref problem } if until > soon || problem.is_some() => Some((until, draft)),
            // It does not leave the list for the moment in which the hub tries it.
            DraftState::Sending if self.late.contains(&draft.id) => Some((soon, draft)),
            _ => None,
        });
        let mut all: Vec<_> = all.collect();
        all.sort_by_key(|(until, _)| *until);
        all
    }

    /// What somebody can still write, or has to look at because it could not be sent.
    pub fn open_drafts(&self) -> impl Iterator<Item = &Draft> {
        self.drafts.iter().filter(|draft| {
            matches!(draft.state, DraftState::Writing | DraftState::Failed { .. }) && says_something(draft)
        })
    }
}

/// Somebody waits for it, in the browser or in another app.
fn show_code(code: &str, mail: &NewMail, cx: &mut App) {
    const WHAT: &str = "Verification code";
    let (thread, from) = (mail.thread, mail.from.called());
    let id = format!("code-{thread}");
    // With a space in the middle, it is easier to read and to type.
    let is_number = code.bytes().all(|c| c.is_ascii_digit());
    let shown = match code.split_at(code.len() / 2) {
        (one, other) if is_number && code.len().is_multiple_of(2) && code.len() > 4 => format!("{one} {other}"),
        _ => code.to_owned(),
    };
    let says = Says {
        everything: line(shown, format!("{WHAT} from {from}")),
        name: line(WHAT, format!("From {from}")),
        nothing: line(WHAT, ""),
    };
    let copy = {
        let (id, code) = (id.clone(), code.to_owned());
        move |cx: &mut App| {
            cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
            let copied = Says::openly("Copied", "The email is marked as read");
            let front = Front::Icon(Icon::Success);
            let live = Live::new(id.clone(), LiveAbout::Codes, front, copied, move |cx| show_thread(thread, cx));
            show_live(Live { large_for: Duration::from_secs(2), ..live }, cx);
            // It has done what it came for.
            let session = Account::session(cx);
            online(cx, async move { session.change_mail(vec![thread], Change::Read(true)).await }).detach();
        }
    };
    // An earlier one is not good for anything any more.
    end_live(&id, cx);
    let front = Front::Icon(Icon::Named("key"));
    let live = Live {
        short: "Code".into(),
        // It takes a moment to get back to where it is needed.
        large_for: Duration::from_secs(30),
        deeds: vec![Deed { name: "Copy".into(), icon: Some(Icon::Copy), then: Rc::new(copy) }],
        ..Live::new(id, LiveAbout::Codes, front, says, move |cx| show_thread(thread, cx))
    };
    show_live(live, cx);
}

/// Whether somebody looks at their mail.
pub fn is_looked_at(cx: &App) -> bool {
    let window = cx.active_window();
    window.is_some_and(|window| hub_app::shown_in(window.window_id(), cx).is_some_and(|shown| shown == MAIL.id))
}

fn tell(mail: NewMail, cx: &mut App) {
    // They see it come.
    if is_looked_at(cx) {
        return;
    }
    let thread = mail.thread;
    let subject = match mail.is_doubtful {
        true => format!("Looks suspicious: {}", mail::subject(&mail.subject)),
        false => mail::subject(&mail.subject),
    };
    let new = Nudge {
        id: format!("mail-{thread}").into(),
        about: About::Mail,
        says: Says::from(mail.from.called().to_owned(), subject, "New email"),
        open: Rc::new(move |cx| show_thread(thread, cx)),
        or: None,
        thing: Some(Thing::new(ThingKind::Mail, thread)),
    };
    nudge(new, cx);
}

/// Whether somebody wrote anything in it. The receivers and the subject of an answer are there by themselves.
fn says_something(draft: &Draft) -> bool {
    let content = &draft.content;
    let is_begun = draft.thread.is_none() && !(content.to.is_empty() && content.subject.trim().is_empty());
    is_begun || !content.text.trim().is_empty() || !draft.files.is_empty() || content.is_for_calendars()
}
