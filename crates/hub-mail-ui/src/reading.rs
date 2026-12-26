//! One conversation: what the assistant says about it, every mail in it, and the answer somebody writes. [`files`] has
//! what came with the mails.

mod doubts;
mod files;

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use gpui_kit::component::{
    input::InputState,
    text::{TextView, TextViewState},
    tooltip::Tooltip,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, ClipboardItem, Context, Entity, EventEmitter, Pixels, Role, ScrollHandle, SharedString,
    StyleRefinement, Subscription, Task, Window, div, px, relative,
};
use hub_app::moments;
use hub_app::{
    AccessChip, Account, HomeAssistant, Loaded, TasksOf, color_of_due, failure, go_to_screen_called, on_change, online,
    online_aside, open,
    words::{ago, capital, due, short_time},
};
use hub_chat_ui::{
    Assistant,
    handling::Arrivals,
    links::{is_meant, safe_links},
    look,
    made::name_of,
};
use hub_client::{
    Error, Session,
    protocol::{
        Audience,
        contacts::{CONTACTS, KNOWN},
        mail::{
            AnswerInvitation, Begins, Change, Draft, DraftState, Invitation, InvitationState, Mail, MailAccess,
            NewDraft, ReplyIdea, Thread, ThreadLine, ToDo, Unsubscribe,
        },
        notices::{Thing, ThingKind},
        papers::Paper,
        search::Named,
    },
};
use hub_papers_ui::Suggestions;
use hub_ui::{
    ActiveStyle, AssistantIcon, Avatar, Button, Coming, Icon, Kind, Link, Notice, Peek, Picked, Scrolls, StyledText,
    Sure, Tick, Tone, high, menu, motion::Appears, progress_ring, pt, smooth,
};
use hub_views::{mail, moments::to_hear_back};
use jiff::{Timestamp, ZonedDateTime};
use uuid::Uuid;

use crate::{
    activity,
    automatic::EMAIL,
    composer::{Composer, Done},
    designed::{Designed, Did, Made, expect, trackers_said, whole},
    ideas::ideas,
    invitation::{self, Deed, Shown, Size},
    labels, leaving,
    links::{self, Sender},
    looks::Looks,
    post::Post,
    signs,
    viewer::Viewer,
    who::{self, Act, Subject},
};

/// Lines of text are easier to follow when they are not longer than this.
const WIDEST: f32 = 780.;
/// How much is free at each side.
const SIDE: f32 = 28.;
/// What a mail says stands to the right of the face of whoever wrote it.
const INDENT: f32 = 50.;
/// More earlier mails than this are behind one line.
const EARLIER: usize = 3;

pub struct Reading {
    pub id: Uuid,
    /// What it is about, as far as anybody knows before it is here.
    subject: Option<SharedString>,
    pub thread: Loaded<Thread>,
    /// Nobody has it open: not yet, or not any more.
    is_ahead: bool,
    /// Something may have changed since it was asked for.
    is_old: bool,
    is_loading: bool,
    /// Until it is here, for whoever opens it.
    coming: Option<Coming>,
    post: Entity<Post>,
    /// What the mails say, laid out.
    texts: HashMap<(Uuid, bool), Entity<TextViewState>>,
    /// Those that have a page, as their senders formatted them.
    designed: HashMap<Uuid, Entity<Designed>>,
    /// Those that are only words, because somebody wanted it like that or because nobody can draw their page.
    plain: HashSet<Uuid>,
    /// Where the link leads that the pointer is over.
    leads_to: Option<SharedString>,
    /// The mails that are folded, or not, because somebody clicked them.
    folded: HashMap<Uuid, bool>,
    /// Those that were new when somebody came here.
    were_new: HashSet<Uuid>,
    /// Those that somebody saw from the first moment. The others appear gently.
    at_once: HashSet<Uuid>,
    /// Those whose earlier mails are in view.
    quotes: HashSet<Uuid>,
    /// What somebody adds to their answer to the invitation in a mail.
    notes: HashMap<Uuid, Entity<InputState>>,
    shows_earlier: bool,
    pub answer: Option<Entity<Composer>>,
    _answers: Option<Subscription>,
    scroll: ScrollHandle,
    /// What the hub does at the moment.
    busy: Option<Busy>,
    said: Option<(Tone, SharedString)>,
    /// What they have to do because of it. The assistant's own is in the thread as well.
    tasks: Option<Entity<TasksOf>>,
    /// What the hub would add because of it, once it has read it like a letter.
    letter: Option<(Uuid, Entity<Suggestions>)>,
    /// What the assistant did with it by itself. It is asked for once somebody sees the conversation.
    handled: Option<Entity<Arrivals>>,
    /// What came with the mails, in small.
    looks: Entity<Looks>,
    /// One of the files, over the whole window.
    viewer: Option<(Entity<Viewer>, Subscription)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Busy {
    Remembering,
    Stopping,
    Answering,
    Summarizing,
    Opening,
}

/// What the page has to do about it.
pub enum Wants {
    Change(Change),
    /// Its mails have been seen.
    Seen,
    /// The assistant had marked this mail in it as read, but they would rather read it themselves.
    Unread(Uuid),
    Sent(Uuid),
    /// Something that waits for its time should not leave after all, because somebody wants to change it.
    Edit(Uuid),
    SendNow(Uuid),
    /// Somebody deleted what they were writing.
    Dropped(Uuid),
    /// Something that has to do with one of the people in it.
    About(Act),
    /// To what happened to it, and why.
    Activity,
}

impl EventEmitter<Wants> for Reading {}

/// Whether the person has not seen all of it yet, also if the assistant has marked it as read for them.
fn is_unseen(line: &ThreadLine) -> bool {
    line.unread || line.read_by_assistant
}

/// The one to answer: the last that somebody else wrote.
fn last_of(thread: &Thread) -> Option<Uuid> {
    let mails = &thread.mails;
    mails.iter().rfind(|mail| !mail.is_mine).or(mails.last()).map(|mail| mail.id)
}

/// The same for an answer that the hub suggests. If nobody has answered the person, that goes to all of those again.
fn begins_of(thread: &Thread) -> Option<Begins> {
    let is_due = thread.line.reminder.as_ref().is_some_and(|reminder| reminder.is_due);
    let own = thread.mails.iter().rfind(|mail| mail.is_mine && is_due);
    own.map(|mail| Begins::AnswerAll(mail.id)).or_else(|| last_of(thread).map(Begins::Answer))
}

/// Tells the pages of the mails how much room they will have in a place of this width.
pub fn make_room(width: Pixels, scale: f32, cx: &mut App) {
    let sheet = width.min(px(WIDEST)) - px(2. * SIDE);
    expect(width, sheet, sheet - px(INDENT), scale, cx);
}

impl Reading {
    /// Gets it ready for whoever may open it, who then calls [`Self::come`].
    pub fn new(id: Uuid, subject: Option<SharedString>, cx: &mut Context<Self>) -> Self {
        on_change(cx, &[hub_client::protocol::mail::MAIL, CONTACTS, KNOWN], |this, cx| {
            this.is_old = true;
            // What nobody has open can wait until somebody does.
            if !this.is_ahead {
                this.load(cx);
            }
        });
        on_change(cx, &["papers"], |this, cx| this.find_letter(cx));
        let mut this = Self {
            id,
            subject,
            thread: Loaded::Loading,
            is_ahead: true,
            is_old: false,
            is_loading: false,
            coming: None,
            post: Post::of(cx),
            texts: HashMap::new(),
            designed: HashMap::new(),
            plain: HashSet::new(),
            leads_to: None,
            folded: HashMap::new(),
            were_new: HashSet::new(),
            at_once: HashSet::new(),
            quotes: HashSet::new(),
            notes: HashMap::new(),
            shows_earlier: false,
            answer: None,
            _answers: None,
            scroll: ScrollHandle::new(),
            busy: None,
            said: None,
            tasks: None,
            letter: None,
            handled: None,
            looks: Looks::of(cx),
            viewer: None,
        };
        cx.observe(&this.looks, |_, _, cx| cx.notify()).detach();
        // Nobody sees the page behind the viewer.
        cx.observe_self(|this, cx| {
            if let Some((viewer, _)) = &this.viewer {
                let (is_busy, said) = (this.busy == Some(Busy::Opening), this.said.clone());
                viewer.update(cx, |viewer, cx| viewer.say(is_busy, said, cx));
            }
        })
        .detach();
        this.load(cx);
        this.find_letter(cx);
        this
    }

    /// Somebody opens it.
    pub fn come(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_ahead = false;
        TasksOf::turn_to(&mut self.tasks, Thing::new(ThingKind::Mail, self.id), cx);
        self.show_handled(cx);
        match &self.thread {
            Loaded::Ready(thread) if is_unseen(&thread.line) => cx.emit(Wants::Seen),
            Loaded::Ready(_) => {}
            Loaded::Loading => self.coming = Some(Coming::new(cx)),
            // It may work now.
            Loaded::Failed(_) => {
                (self.thread, self.coming, self.is_old) = (Loaded::Loading, Some(Coming::new(cx)), true);
            }
        }
        if self.is_old {
            self.load(cx);
        }
        for designed in self.designed.values() {
            designed.update(cx, Designed::come);
        }
        // Somebody began an answer before.
        let begun = self.post.read(cx).open_drafts().find(|draft| draft.thread == Some(self.id)).cloned();
        if let Some(draft) = begun {
            self.show_answer(draft, false, window, cx);
        }
    }

    /// Whoever sees the conversation has seen what they were told about it.
    fn show_handled(&mut self, cx: &mut Context<Self>) {
        let thing = Thing::new(ThingKind::Mail, self.id);
        let assistant = Assistant::listening(cx);
        assistant.update(cx, |assistant, cx| assistant.read_about_thing(&thing, cx));
        let this = cx.weak_entity();
        self.handled.get_or_insert_with(|| {
            cx.new(|cx| {
                Arrivals::about(thing, EMAIL, cx).marks_unread(move |mail, cx| {
                    let _ = this.update(cx, |_, cx| cx.emit(Wants::Unread(mail)));
                    Task::ready(Ok(()))
                })
            })
        });
    }

    /// Asks for it, one time after the other. What is there already stays until the answer comes.
    fn load(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.is_loading, true) {
            self.is_old = true;
            return;
        }
        self.is_old = false;
        let (session, id) = (Account::session(cx), self.id);
        let answer = online_aside(cx, async move { session.mail_thread(id).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.is_loading = false;
                match answer {
                    Ok(thread) => {
                        let new = thread.mails.iter().filter(|mail| mail.unread).map(|mail| mail.id);
                        this.were_new.extend(new);
                        if is_unseen(&thread.line) && !this.is_ahead {
                            cx.emit(Wants::Seen);
                        }
                        // Whoever came here from a search may have named one of its mails.
                        this.id = thread.line.id;
                        this.take_in(thread, cx);
                    }
                    Err(error) => {
                        let words = failure(&error, cx);
                        if this.thread.ready().is_none() {
                            this.thread = Loaded::Failed(words);
                        }
                    }
                }
                this.coming = None;
                if this.is_old && !this.is_ahead {
                    this.load(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn take_in(&mut self, thread: Thread, cx: &mut Context<Self>) {
        if let Some(answer) = &self.answer {
            answer.update(cx, |answer, cx| answer.suggest(thread.replies.clone(), cx));
        }
        // The pages of the mails come with their words, so this asks for them right away.
        let count = thread.mails.len();
        let is_first = self.thread.ready().is_none();
        for (at, mail) in thread.mails.iter().enumerate() {
            if self.is_folded(at + 1 == count, mail) {
                continue;
            }
            if self.shows_design(mail) {
                self.design(mail, cx);
            }
            if is_first {
                self.at_once.insert(mail.id);
            }
        }
        self.thread = Loaded::Ready(thread);
    }

    /// Asks the hub for something, and says what came of it.
    fn ask<T: Send + 'static, F>(
        &mut self,
        busy: Busy,
        call: impl FnOnce(Session) -> F,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) where
        F: Future<Output = Result<T, Error>> + Send + 'static,
    {
        self.busy = Some(busy);
        self.said = None;
        let answer = online(cx, call(Account::session(cx)));
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = None;
                match answer {
                    Ok(value) => done(this, value, window, cx),
                    Err(error) => this.said = Some((Tone::Critical, failure(&error, cx))),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    // Answers

    pub fn begin(&mut self, begins: Begins, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(answer) = &self.answer {
            answer.update(cx, |answer, cx| answer.focus(window, cx));
            self.scroll.scroll_to_bottom();
            return;
        }
        let new = NewDraft { mailbox: None, begins: Some(begins) };
        let done = |this: &mut Self, draft, window: &mut Window, cx: &mut Context<Self>| {
            this.show_answer(draft, true, window, cx);
            if let Some(answer) = &this.answer {
                answer.update(cx, |answer, cx| answer.focus(window, cx));
            }
        };
        self.ask(Busy::Answering, async move |session| session.begin_mail(&new).await, done, window, cx);
    }

    /// To the last mail that somebody else wrote.
    pub fn begin_answer(&mut self, all: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(last) = self.last(cx) else { return };
        self.begin(if all { Begins::AnswerAll(last) } else { Begins::Answer(last) }, window, cx);
    }

    /// Begins the answer that somebody chose, and has the assistant write it.
    pub fn take(&mut self, idea: ReplyIdea, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(answer) = &self.answer {
            answer.update(cx, |answer, cx| answer.take(&idea, window, cx));
            return self.show_end(window, cx);
        }
        let (id, known) = (self.id, self.thread.ready().and_then(begins_of));
        let begin = async move |session: Session| {
            let begins = match known {
                Some(begins) => Some(begins),
                // Somebody chose it before the conversation was here.
                None => begins_of(&session.mail_thread(id).await?),
            };
            session.begin_mail(&NewDraft { mailbox: None, begins }).await
        };
        let done = move |this: &mut Self, draft, window: &mut Window, cx: &mut Context<Self>| {
            this.show_answer(draft, true, window, cx);
            if let Some(answer) = &this.answer {
                answer.update(cx, |answer, cx| answer.take(&idea, window, cx));
            }
        };
        self.ask(Busy::Answering, begin, done, window, cx);
    }

    /// The invitation in one of the mails here.
    fn invitation_in(&mut self, mail: Uuid) -> Option<&mut Invitation> {
        let Loaded::Ready(thread) = &mut self.thread else { return None };
        thread.mails.iter_mut().find(|one| one.id == mail)?.invitation.as_deref_mut()
    }

    fn begin_note(&mut self, mail: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let note = cx.new(|cx| InputState::new(window, cx).placeholder("Sent with your reply"));
        note.update(cx, |note, cx| note.focus(window, cx));
        self.notes.insert(mail, note);
        cx.notify();
    }

    fn about_invitation(&mut self, mail: Uuid, deed: Deed, window: &mut Window, cx: &mut Context<Self>) {
        let said = match deed {
            Deed::AnotherTime(idea) => return self.take(idea, window, cx),
            Deed::Join(link) => {
                let its = self.thread.ready().and_then(|thread| thread.mails.iter().find(|one| one.id == mail));
                let sender = its.map(Sender::of).unwrap_or_default();
                return links::follow("Join video call", &link, &sender, window, cx);
            }
            Deed::Remove => None,
            Deed::Say(answer) => {
                let words = self.notes.get(&mail).map(|note| note.read(cx).value().trim().to_owned());
                Some(AnswerInvitation { answer, words: words.unwrap_or_default() })
            }
        };
        let Some(shown) = self.invitation_in(mail) else { return };
        let before = shown.clone();
        let answer = said.as_ref().map(|said| said.answer).filter(|_| before.state == InvitationState::Asks);
        if let (Some(answer), Some(said)) = (answer, &said) {
            if before.answer == Some(answer) && said.words.is_empty() {
                return;
            }
            // The hub needs a moment, and nobody should wonder whether it worked.
            (shown.answer, shown.told) = (Some(answer), None);
            if let Loaded::Ready(thread) = &mut self.thread {
                thread.line.to_answer = false;
            }
        }
        let (this, asked) = (cx.weak_entity(), before.clone());
        let took = move |now: Option<Invitation>, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                match &now {
                    Some(_) => drop(this.notes.remove(&mail)),
                    None => this.load(cx),
                }
                // Somebody may have changed their mind already.
                let shown = this.invitation_in(mail).filter(|shown| answer.is_none() || shown.answer == answer);
                if let Some(shown) = shown {
                    *shown = now.unwrap_or(before);
                }
                cx.notify();
            });
        };
        invitation::say(mail, &asked, said, took, cx);
        cx.notify();
    }

    pub fn pass_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(last) = self.thread.ready().and_then(|thread| thread.mails.last()).map(|mail| mail.id) else { return };
        self.begin(Begins::PassOn(last), window, cx);
    }

    fn last(&self, _: &App) -> Option<Uuid> {
        last_of(self.thread.ready()?)
    }

    pub fn show_answer(&mut self, draft: Draft, is_new: bool, window: &mut Window, cx: &mut Context<Self>) {
        let answer = cx.new(|cx| Composer::new(draft, is_new, window, cx));
        if let Some(thread) = self.thread.ready() {
            answer.update(cx, |answer, cx| answer.suggest(thread.replies.clone(), cx));
        }
        self._answers = Some(cx.subscribe_in(&answer, window, |this, _, done: &Done, window, cx| {
            match done {
                Done::Written => return this.show_end(window, cx),
                Done::Dropped(id) => cx.emit(Wants::Dropped(*id)),
                Done::Sent(id) => {
                    cx.emit(Wants::Sent(*id));
                    this.show_end(window, cx);
                }
            }
            this.answer = None;
            cx.notify();
        }));
        self.answer = Some(answer);
        self.show_end(window, cx);
        cx.notify();
    }

    /// Down to the end, as soon as what is new there has been drawn.
    fn show_end(&self, window: &mut Window, cx: &mut Context<Self>) {
        let scroll = self.scroll.clone();
        window.on_next_frame(move |window, _| {
            scroll.scroll_to_bottom();
            window.refresh();
        });
        // Some of it is still growing for a moment.
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            this.update(cx, |this, cx| {
                this.scroll.scroll_to_bottom();
                cx.notify();
            })
        })
        .detach();
    }

    /// Somebody goes to another conversation. They see this one until that is there.
    pub fn go(&mut self, cx: &mut App) {
        self.leave(cx);
        self.is_ahead = true;
    }

    /// Lets go of what somebody was writing.
    pub fn leave(&mut self, cx: &mut App) {
        if let Some(answer) = &self.answer {
            answer.update(cx, Composer::leave);
        }
    }

    // What the assistant does with it

    /// Has the hub look for dates, bills and chores, and shows them right here.
    pub fn remember(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.id;
        let done = |this: &mut Self, paper: Paper, _: &mut Window, cx: &mut Context<Self>| {
            this.show_letter(paper.id, cx);
        };
        self.ask(Busy::Remembering, async move |session| session.remember_mail(id).await, done, window, cx);
    }

    fn show_letter(&mut self, paper: Uuid, cx: &mut Context<Self>) {
        if self.letter.as_ref().is_none_or(|(shown, _)| *shown != paper) {
            self.letter = Some((paper, Suggestions::new(paper, cx)));
            cx.notify();
        }
    }

    /// The hub may have looked for them before, also because the assistant asked it to.
    fn find_letter(&self, cx: &mut Context<Self>) {
        let answer = Suggestions::of(Thing::new(ThingKind::Mail, self.id), cx);
        cx.spawn(async move |this, cx| {
            if let Some(paper) = answer.await {
                let _ = this.update(cx, |this, cx| this.show_letter(paper, cx));
            }
        })
        .detach();
    }

    pub fn unsubscribe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(thread) = self.thread.ready() else { return };
        let who = thread.mails.last().map(|mail| mail.from.called().to_owned()).unwrap_or_default();
        match thread.unsubscribe.clone() {
            Some(Unsubscribe::OnPage { address }) => {
                let words = "To unsubscribe, you have to visit their website. This confirms that your address is \
                             active, so only continue if you trust the sender.";
                let open = move |cx: &mut App| cx.open_url(&address);
                Sure::ask(format!("Unsubscribe from {who}?"), words, "Open website", "Cancel", open, window, cx);
            }
            Some(Unsubscribe::ByHub) => {
                let (this, handle) = (cx.weak_entity(), window.window_handle());
                let stop = move |cx: &mut App| {
                    let this = this.clone();
                    let _ = handle.update(cx, |_, window, cx| this.update(cx, |this, cx| this.stop_them(window, cx)));
                };
                let words = "Your hub sends them an unsubscribe request. Emails you've already received stay.";
                Sure::ask(format!("Unsubscribe from {who}?"), words, "Unsubscribe", "Cancel", stop, window, cx);
            }
            None => {}
        }
    }

    fn stop_them(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.id;
        let done = |this: &mut Self, (): (), _: &mut Window, _: &mut Context<Self>| {
            this.said = Some((Tone::Success, "Unsubscribe request sent.".into()));
        };
        self.ask(Busy::Stopping, async move |session| session.unsubscribe_mail(id).await, done, window, cx);
    }

    // Files and pages

    fn open_page(&mut self, mail: Uuid, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let fetch = async move |path: std::path::PathBuf| {
            let page = whole(&session, mail).await?;
            tokio::fs::write(path, page).await.map_err(|error| Error::Disk(error.into()))
        };
        let opened = open::open_elsewhere(mail, "Mail.html", fetch, cx);
        self.wait_for(opened, cx);
    }

    fn wait_for(&mut self, opened: Task<Result<(), Error>>, cx: &mut Context<Self>) {
        self.busy = Some(Busy::Opening);
        self.said = None;
        cx.spawn(async move |this, cx| {
            let answer = opened.await;
            this.update(cx, |this, cx| {
                this.busy = None;
                if let Err(error) = answer {
                    this.said = Some((Tone::Critical, failure(&error, cx)));
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    // Drawing

    /// What a mail says. It is laid out once, and can be selected.
    fn text(&mut self, mail: &Mail, is_quote: bool, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let text = if is_quote { &mail.quoted } else { &mail.text };
        let (sender, all) = (Sender::of(mail), SharedString::from(text.clone()));
        let state =
            self.texts.entry((mail.id, is_quote)).or_insert_with(|| cx.new(|cx| TextViewState::markdown(text, cx)));
        let ink = if is_quote { style.colors.text_secondary } else { style.colors.text };
        safe_links(TextView::new(state))
            .on_link_click(move |address, event, window, cx| {
                if is_meant(event) {
                    links::follow(links::words_of(&all, address), address, &sender, window, cx);
                }
            })
            .selectable(true)
            .style(look::markdown(&style, cx))
            .text_reading(&style)
            .max_w(style.metrics.measure)
            .text_color(ink)
            .list_style(StyleRefinement::default().text_color(ink.opacity(0.75)))
            .into_any_element()
    }

    fn shows_design(&self, mail: &Mail) -> bool {
        mail.has_page && !self.plain.contains(&mail.id)
    }

    /// A mail with the formatting of its sender, which is drawn from the first time that somebody sees it.
    fn design(&mut self, mail: &Mail, cx: &mut Context<Self>) -> Entity<Designed> {
        let sender = Sender::of(mail);
        if let Some(known) = self.designed.get(&mail.id) {
            known.update(cx, |designed, _| designed.sender = sender);
            return known.clone();
        }
        let shows_earlier = self.quotes.contains(&mail.id);
        let made = match self.thread {
            _ if self.is_ahead => Made::Ahead,
            Loaded::Ready(_) => Made::InView,
            _ => Made::Along,
        };
        let designed = cx.new(|cx| Designed::new(mail, shows_earlier, made, cx));
        let mail = mail.id;
        cx.subscribe(&designed, move |this, _, did: &Did, cx| {
            match did {
                Did::Failed => drop(this.plain.insert(mail)),
                Did::Shown => {}
                Did::Over(to) => this.leads_to = to.clone(),
            }
            cx.notify();
        })
        .detach();
        self.designed.insert(mail, designed.clone());
        designed
    }

    fn avatar(mail: &Mail, size: f32, cx: &App) -> Avatar {
        match mail.is_mine {
            true => who::my_avatar(px(size), cx),
            false => who::avatar(&mail.from, px(size)),
        }
    }

    /// Something in a mail that says more about its sender.
    fn sender(
        &self,
        id: &'static str,
        turn: usize,
        mail: &Mail,
        trigger: impl IntoElement,
        cx: &Context<Self>,
    ) -> Peek {
        let subject = Subject { party: mail.from.clone(), doubts: mail.doubts.clone() };
        let this = cx.weak_entity();
        who::peek((id, turn), subject, trigger, move |act, _, cx| {
            let _ = this.update(cx, |_, cx| cx.emit(Wants::About(act)));
        })
    }

    /// The light of the assistant with what it says, and what it can do about it.
    fn advice(&self, thread: &Thread, cx: &mut Context<Self>) -> Option<AnyElement> {
        let style = cx.style();
        let c = &style.colors;
        let line = &thread.line;
        let is_busy = |what| self.busy == Some(what);
        let open_to_do = line.to_do.as_ref().filter(|to_do| !to_do.is_done);
        let ideas = (self.answer.is_none() && !thread.replies.is_empty()).then(|| {
            let this = cx.weak_entity();
            let pick = move |idea: &ReplyIdea, window: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.take(idea.clone(), window, cx));
            };
            ideas("advice", &thread.replies, pick, cx)
        });
        // Then what waits for an answer is the invitation, which has its own buttons.
        let is_invited = thread.mails.iter().filter_map(|mail| mail.invitation.as_ref()).any(|one| one.waits());
        let mut deeds: Vec<AnyElement> = Vec::new();
        if line.to_answer && self.answer.is_none() && !is_invited {
            // The replies above are one click away. This one is for own words.
            let answer = Button::new("answer", if ideas.is_some() { "Write a reply" } else { "Reply" })
                .icon(Icon::Reply)
                .busy(is_busy(Busy::Answering))
                .on_click(cx.listener(|this, _, window, cx| this.begin_answer(false, window, cx)));
            deeds.push(answer.into_any_element());
            // Otherwise there is something to tick.
            if open_to_do.is_none() {
                let done = Button::new("no-answer", "Doesn't need a reply")
                    .kind(Kind::Subtle)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Wants::Change(Change::ToAnswer(false)))));
                deeds.push(done.into_any_element());
            }
        }
        // A reply that agrees to a time adds it as well, and to the time that they chose.
        if line.to_remember && !is_invited && !thread.replies.iter().any(|idea| idea.event.is_some()) {
            let remember = Button::new("remember", "Add to calendar")
                .icon(Icon::Calendar)
                .busy(is_busy(Busy::Remembering))
                .on_click(cx.listener(|this, _, window, cx| this.remember(window, cx)));
            deeds.push(remember.into_any_element());
        }
        if thread.unsubscribe.is_some() && line.kind == hub_client::protocol::mail::Kind::News {
            let stop = Button::new("stop", "Unsubscribe")
                .icon(Icon::Named("not-allowed"))
                .busy(is_busy(Busy::Stopping))
                .on_click(cx.listener(|this, _, window, cx| this.unsubscribe(window, cx)));
            deeds.push(stop.into_any_element());
        }
        if thread.points.is_empty() && self.is_long(thread, cx) {
            let summarize = Button::new("summarize", "Summarize")
                .icon(Icon::Assistant)
                .busy(is_busy(Busy::Summarizing))
                .on_click(cx.listener(|this, _, window, cx| this.summarize(window, cx)));
            deeds.push(summarize.into_any_element());
        }
        let overdue = line.reminder.as_ref().filter(|reminder| reminder.is_due);
        if overdue.is_some() && self.answer.is_none() {
            let now = moments::now();
            let moments = to_hear_back(now);
            let later = Button::new("remind-later", "Remind me later").icon(Icon::Bell);
            let this = cx.weak_entity();
            let options = moments::options("Remind me if no one replies", &moments, now);
            let later = menu("remind-later-menu", later, Anchor::TopLeft, options, move |index, window, cx| {
                let this = this.clone();
                let then = move |at: Timestamp, _: &mut Window, cx: &mut App| {
                    let _ = this.update(cx, |_, cx| cx.emit(Wants::Change(Change::Remind(Some(at)))));
                };
                moments::picked(&moments, index, "Remind me if no one replies", "Set reminder", then, window, cx);
            });
            let done = Button::new("no-reminder", "No reply needed")
                .kind(Kind::Subtle)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(Wants::Change(Change::Remind(None)))));
            deeds.extend([later.into_any_element(), done.into_any_element()]);
        }
        let to_do = line.to_do.as_ref().map(|to_do| self.to_do(to_do, cx));
        let own = line.to_do.as_ref().and_then(|to_do| to_do.task);
        let tasks = self.tasks.as_ref().map(|tasks| TasksOf::lines(tasks, |one| Some(one.id) != own, cx));
        let tasks = tasks.unwrap_or_default();
        if line.gist.is_none() && thread.points.is_empty() && to_do.is_none() && tasks.is_empty() && deeds.is_empty() {
            return None;
        }
        let large = || div().text_reading(&style).max_w(style.metrics.measure);
        // The points say the same as the one sentence, and more.
        let points = thread.points.iter().map(|point| {
            div()
                .flex()
                .items_start()
                .gap(px(10.))
                .child(div().flex_none().mt(pt(9.)).size(px(5.)).rounded_full().bg(c.accent))
                .child(large().flex_1().min_w_0().child(point.clone()))
        });
        let points = (!thread.points.is_empty()).then(|| div().flex().flex_col().gap(px(4.)).children(points));
        // Nobody has said anything since then, so what they had asked is the news.
        let awaits = overdue.map(|reminder| {
            let sent = mail::sent(reminder, &ZonedDateTime::now());
            let why = reminder.why.as_ref().map(|why| format!("{}. ", why.trim_end_matches('.'))).unwrap_or_default();
            format!("{why}No one has replied. {sent}.")
        });
        let gist = awaits.or_else(|| line.gist.clone().filter(|_| points.is_none())).map(|gist| large().child(gist));
        let has_words = gist.is_some() || points.is_some();
        let light = has_words.then(|| AssistantIcon::new("advice", px(22.)).working(self.busy.is_some()));
        let words = has_words.then(|| {
            let words = div().flex_1().min_w_0().pt(px(1.)).children(gist).children(points);
            div().flex().items_start().gap(px(14.)).children(light).child(words)
        });
        let below = || div().when(has_words, |this| this.pl(px(36.)));
        let row = || below().flex().flex_wrap().gap(px(8.));
        // Asking again is one of the few things to do then, so it stands with the others.
        let (ideas, deeds) = match ideas {
            Some(ideas) if overdue.is_some() => (Some(row().child(ideas).children(deeds)), None),
            ideas => (ideas.map(|ideas| below().child(ideas)), (!deeds.is_empty()).then(|| row().children(deeds))),
        };
        let read_by = thread.read_by.as_ref().and_then(|deed| deed.model.as_ref()).map(|model| {
            div()
                .id("read-by")
                .role(Role::Link)
                .aria_label("Show activity")
                .text_caption(&style)
                .cursor_pointer()
                .hover(|this| this.underline())
                .on_click(cx.listener(|_, _, _, cx| cx.emit(Wants::Activity)))
                .child(format!("Read by {}", name_of(model)))
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .px(px(16.))
                .py(px(14.))
                .rounded(px(14.))
                .bg(c.subtle_hover)
                .children(words)
                .children(to_do.map(|to_do| below().child(to_do)))
                .children(tasks.into_iter().map(|task| below().child(task)))
                .child(smooth("ideas").in_gap(px(12.)).children(ideas))
                .children(deeds)
                .children(read_by.map(|read_by| below().child(read_by)))
                .into_any_element(),
        )
    }

    /// Whether it takes a while to read all of it, and the assistant may.
    fn is_long(&self, thread: &Thread, cx: &App) -> bool {
        const MAILS: usize = 3;
        const LETTERS: usize = 1800;
        let letters: usize = thread.mails.iter().map(|mail| mail.text.len()).sum();
        (thread.mails.len() >= MAILS || letters > LETTERS) && self.helps_with(&thread.line, cx)
    }

    /// Whether the assistant may read it and write about it.
    fn helps_with(&self, line: &ThreadLine, cx: &App) -> bool {
        let access = self.post.read(cx).mailbox(line.mailbox).map(|mailbox| mailbox.details.access);
        !line.is_doubtful && access.is_some_and(|access| access != MailAccess::Off)
    }

    fn summarize(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.id;
        let done = |this: &mut Self, thread, _: &mut Window, cx: &mut Context<Self>| this.take_in(thread, cx);
        self.ask(Busy::Summarizing, async move |session| session.summarize_mail(id).await, done, window, cx);
    }

    /// What there is to do because of it, to be ticked, and what that means.
    fn to_do(&self, to_do: &ToDo, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let is_done = to_do.is_done;
        let this = cx.weak_entity();
        let tick = move |on, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |_, cx| cx.emit(Wants::Change(Change::Done(on))));
        };
        let due = to_do.due.filter(|_| !is_done).map(|day| {
            let (said, urgency) = due(day, ZonedDateTime::now().date());
            div().flex_none().text_caption(&style).text_color(color_of_due(urgency, c)).child(said)
        });
        // The day goes below the words where both don't fit beside each other.
        let words = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(12.))
            .child(
                div()
                    .min_w_0()
                    .text_strong(&style)
                    .when(is_done, |this| this.line_through().text_color(c.text_tertiary))
                    .child(to_do.text.clone()),
            )
            .children(due);
        let line = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(Tick::new("done", format!("Mark “{}” as done", to_do.text), is_done).on_change(tick))
            .child(words);
        let about = mail::about_to_do(to_do, &HomeAssistant::begins(cx), ZonedDateTime::now().date());
        let list =
            to_do.task.map(|_| Link::new("to-dos", "Open To-do", |_, _, cx| go_to_screen_called("To-do".into(), cx)));
        let wrong = (!is_done).then(|| {
            let wrong = cx.listener(|_, _, _, cx| cx.emit(Wants::Change(Change::NoToDo(true))));
            Link::new("no-to-do", "Not a task", wrong)
        });
        let about = div()
            // Below the words, which are beside the box.
            .pl(px(35.))
            .max_w(style.metrics.measure)
            .flex()
            .flex_col()
            .items_start()
            .gap(px(4.))
            .child(div().text_caption(&style).child(about))
            .child(div().flex().flex_wrap().gap_x(px(16.)).children(list).children(wrong));
        div().flex().flex_col().gap(px(4.)).child(line).child(about).into_any_element()
    }

    /// Its labels, and why it is where it is. Each can be taken off here.
    fn states(&self, thread: &Thread, cx: &mut Context<Self>) -> Option<AnyElement> {
        let style = cx.style();
        let c = &style.colors;
        let line = &thread.line;
        let post = self.post.read(cx);
        let mut chips: Vec<AnyElement> = Vec::new();
        for (index, label) in line.labels.iter().filter_map(|id| post.label(*id)).enumerate() {
            let id = label.id;
            let remove = Button::icon_only(("no-label", index), Icon::Close, format!("Remove “{}”", label.name))
                .small()
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(Wants::Change(Change::Label { label: id, on: false }));
                }));
            chips.push(labels::large_chip(label, cx).child(remove).into_any_element());
        }
        let state = |icon: Icon, words: String, deed: Option<(&'static str, Change)>| {
            let undo = deed.map(|(name, change)| {
                Button::new(name, name)
                    .kind(Kind::Subtle)
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Wants::Change(change))))
            });
            div()
                .flex()
                .items_center()
                .max_w_full()
                .gap(px(6.))
                .text_body(&style)
                .text_color(c.text_secondary)
                .child(icon.size(px(16.)))
                .child(div().min_w_0().child(words))
                .children(undo.map(|undo| div().flex_none().child(undo)))
                .into_any_element()
        };
        if let Some(until) = line.snoozed_until {
            let words = format!("Snoozed until {}", moments::until(until));
            chips.push(state(Icon::Clock, words, Some(("Unsnooze", Change::Snooze(None)))));
        }
        if let Some(reminder) = line.reminder.as_ref().filter(|reminder| !reminder.is_due) {
            let why = reminder.why.as_ref().map(|why| format!("{}. ", why.trim_end_matches('.'))).unwrap_or_default();
            let words = format!("{why}Reminder {} if no one replies", moments::until(reminder.at));
            chips.push(state(Icon::Bell, words, Some(("Remove reminder", Change::Remind(None)))));
        }
        if line.muted {
            let words = "New emails here skip the inbox".to_owned();
            chips.push(state(Icon::Named("mute"), words, Some(("Unmute", Change::Mute(false)))));
        }
        // Nobody should have to guess who has put it there.
        let service = post.mailbox(line.mailbox).map_or("your email provider", mail::service);
        let moved = thread.moved.as_ref().and_then(|deed| Some((activity::moved(deed, service, cx)?, deed)));
        let by = match moved {
            Some((words, deed)) => Some((words, activity::sign(&deed.by))),
            None => thread.rule.map(|_| ("Sorted by a rule".to_owned(), Icon::Named("filter"))),
        };
        chips.extend(by.map(|(words, icon)| {
            Button::new("moved-by", words)
                .kind(Kind::Subtle)
                .icon(icon)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(Wants::Activity)))
                .into_any_element()
        }));
        (!chips.is_empty())
            .then(|| div().flex().flex_wrap().items_center().gap(px(8.)).children(chips).into_any_element())
    }

    /// One line for a mail that somebody knows already.
    fn small(&self, mail: &Mail, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let id = mail.id;
        let name = if mail.is_mine { "You" } else { mail.from.called() };
        let beginning: String = mail.text.split_whitespace().take(30).collect::<Vec<_>>().join(" ");
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(format!("Mail from {name}"))
            .flex()
            .items_center()
            .gap(px(12.))
            .h(high(46.))
            .px(px(12.))
            .mx(px(-12.))
            .rounded(style.metrics.card_radius)
            .hover(|this| this.bg(c.subtle_hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.folded.insert(id, false);
                cx.notify();
            }))
            .child(Self::avatar(mail, 28., cx))
            .child(div().flex_none().text_strong(&style).child(name.to_owned()))
            .child(div().flex_1().min_w_0().truncate().text_body(&style).text_color(c.text_secondary).child(beginning))
            .child(div().flex_none().text_caption(&style).child(short_time(mail.at, &ZonedDateTime::now())))
            .into_any_element()
    }

    /// The answers that are on their way out. They stand where they will be in a moment.
    fn leaving(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let drafts = self.post.read(cx).drafts.iter().filter(|draft| draft.thread == Some(self.id));
        let drafts = drafts.filter(|draft| matches!(draft.state, DraftState::Waiting { .. } | DraftState::Sending));
        let drafts: Vec<Draft> = drafts.cloned().collect();
        let this = cx.weak_entity();
        let show = |draft: Draft| {
            let (this, id) = (this.clone(), draft.id);
            let act = move |act: leaving::Act, _: &mut Window, cx: &mut App| {
                let wants = match act {
                    leaving::Act::Edit => Wants::Edit(id),
                    leaving::Act::SendNow => Wants::SendNow(id),
                };
                let _ = this.update(cx, |_, cx| cx.emit(wants));
            };
            leaving::card(&draft, act, cx).border_t_1().appears("leaving").into_any_element()
        };
        drafts.into_iter().map(show).collect()
    }

    /// Everything that somebody can do with one mail.
    fn more(&self, mail: &Mail, name: &str, turn: usize, cx: &mut Context<Self>) -> AnyElement {
        #[derive(Clone, Copy)]
        enum Deed {
            Begin(Begins),
            Find,
            Copy,
            Rule,
            Block,
            Design(bool),
            Bright(bool),
            Browser,
        }
        let id = mail.id;
        let shows_design = self.shows_design(mail);
        let mut options = vec![
            (Picked::from("Reply").icon(Icon::Reply), Deed::Begin(Begins::Answer(id))),
            (Picked::from("Reply all").icon(Icon::People), Deed::Begin(Begins::AnswerAll(id))),
            (Picked::from("Forward").icon(Icon::Forward), Deed::Begin(Begins::PassOn(id))),
        ];
        if mail.has_page {
            let words = if shows_design { "Show text only" } else { "Show original formatting" };
            options.push((Picked::from(words).icon(Icon::Named("format")).divided(), Deed::Design(!shows_design)));
            if let Some(design) = self.designed.get(&id).filter(|_| shows_design && cx.style().dark) {
                let is_bright = design.read(cx).is_bright;
                let words = if is_bright { "Use dark background" } else { "Use original colors" };
                options.push((Picked::from(words).icon(Icon::Named("sun")), Deed::Bright(!is_bright)));
            }
            options.push((Picked::from("Open in browser").icon(Icon::Globe), Deed::Browser));
        }
        if !mail.is_mine {
            let find = Picked::from("Show all emails").icon(Icon::Search).heading(name.to_owned()).divided();
            options.extend([
                (find, Deed::Find),
                (Picked::from("Copy address").icon(Icon::Copy), Deed::Copy),
                (Picked::from("Create rule").icon(Icon::Named("filter")), Deed::Rule),
                (Picked::from("Block").icon(Icon::Shield), Deed::Block),
            ]);
        }
        let (options, deeds): (Vec<_>, Vec<_>) = options.into_iter().unzip();
        let (this, from) = (cx.weak_entity(), mail.from.clone());
        let button = Button::icon_only(("mail-more", turn), Icon::More, "More");
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let (from, Some(deed)) = (from.clone(), deeds.get(index).copied()) else { return };
            let _ = this.update(cx, |this, cx| match deed {
                Deed::Begin(begins) => this.begin(begins, window, cx),
                Deed::Find => cx.emit(Wants::About(Act::Find(format!("from:{}", from.address).into()))),
                Deed::Copy => cx.write_to_clipboard(ClipboardItem::new_string(from.address)),
                Deed::Rule => cx.emit(Wants::About(Act::Rule(from))),
                Deed::Block => cx.emit(Wants::About(Act::Block(from))),
                Deed::Design(shows) => {
                    match shows {
                        true => this.plain.remove(&id),
                        false => this.plain.insert(id),
                    };
                    this.leads_to = None;
                    cx.notify();
                }
                Deed::Bright(is_bright) => {
                    if let Some(design) = this.designed.get(&id) {
                        design.update(cx, |design, cx| design.set_bright(is_bright, cx));
                    }
                }
                Deed::Browser => this.open_page(id, cx),
            });
        };
        menu(("mail-menu", turn), button, Anchor::TopRight, options, pick).into_any_element()
    }

    fn invitation(&self, mail: &Mail, one: &Invitation, cx: &mut Context<Self>) -> AnyElement {
        let id = mail.id;
        let (this, note_this) = (cx.weak_entity(), cx.weak_entity());
        let on_note = move |window: &mut Window, cx: &mut App| {
            let _ = note_this.update(cx, |this, cx| this.begin_note(id, window, cx));
        };
        let line = self.thread.ready().map(|thread| &thread.line);
        let shown = Shown {
            mail: id,
            invitation: one,
            size: Size::Whole { note: self.notes.get(&id), on_note: Rc::new(on_note) },
            can_write: self.answer.is_none() && line.is_some_and(|line| self.helps_with(line, cx)),
        };
        let on = move |deed: Deed, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.about_invitation(id, deed, window, cx));
        };
        invitation::card(&shown, on, cx)
    }

    fn mail(&mut self, mail: &Mail, can_fold: bool, turn: usize, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = style.colors.clone();
        let id = mail.id;
        let mine = self.post.read(cx).addresses();
        let name = if mail.is_mine { "You".to_owned() } else { mail.from.called().to_owned() };
        let to = mail::receivers(&mail.to, &mail.cc, &mine);
        // Whoever pretends to be somebody else has another address.
        let shows_address = !mail.is_mine && !mail.from.name.is_empty();
        let more = self.more(mail, &name, turn, cx);
        let to = div().truncate().text_caption(&style).child(to);
        let details = who::details(("details", turn), mail, to);
        let design = self.shows_design(mail).then(|| self.design(mail, cx));
        let trackers = design.as_ref().and_then(|design| trackers_said(design.read(cx).trackers())).map(|words| {
            div()
                .id(("trackers", turn))
                .flex_none()
                .child(Icon::Shield.size(px(15.)).text_color(c.text_tertiary))
                .tooltip(move |window, cx| Tooltip::new(words.clone()).build(window, cx))
        });
        let face = Self::avatar(mail, 38., cx);
        let title = div().truncate().text_strong(&style).child(name);
        // There is nothing to say about oneself.
        let (face, title) = match mail.is_mine {
            true => (face.into_any_element(), title.into_any_element()),
            false => (
                self.sender("sender-face", turn, mail, face, cx).into_any_element(),
                self.sender("sender-name", turn, mail, title, cx).into_any_element(),
            ),
        };
        let head = div()
            .id(("mail-head", turn))
            .flex()
            .items_center()
            .gap(px(12.))
            .when(can_fold, |this| {
                this.on_click(cx.listener(move |this, _, _, cx| {
                    this.folded.insert(id, true);
                    this.at_once.remove(&id);
                    cx.notify();
                }))
            })
            .child(face)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(8.))
                            .child(div().flex_none().max_w_full().child(title))
                            .when(shows_address, |this| {
                                let address = mail.from.address.clone();
                                this.child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_caption(&style)
                                        .text_color(c.text_tertiary)
                                        .child(address),
                                )
                            }),
                    )
                    .child(div().flex().child(details)),
            )
            .child(div().flex_none().text_caption(&style).child(capital(&ago(mail.at))))
            .children(trackers)
            .child(more);
        // Its words are there at once, and the page may not be.
        let needs_words = design.as_ref().is_none_or(|design| design.read(cx).needs_words());
        let is_sheet = design.as_ref().is_some_and(|design| design.read(cx).is_sheet(cx));
        let text = (needs_words && !mail.text.trim().is_empty()).then(|| self.text(mail, false, cx));
        let is_empty = text.is_none() && design.is_none() && mail.files.is_empty();
        let shows_quote = self.quotes.contains(&id);
        let quote = (shows_quote && design.is_none()).then(|| {
            let quoted = self.text(mail, true, cx);
            div().pl(px(14.)).border_l_2().border_color(c.divider).child(quoted)
        });
        let has_quote = match &design {
            Some(design) => design.read(cx).has_earlier(),
            None => !mail.quoted.is_empty(),
        };
        let quote_button = has_quote.then(|| {
            let name = if shows_quote { "Hide quoted text" } else { "Show quoted text" };
            let button =
                Button::icon_only(("quote", turn), Icon::More, name).on_click(cx.listener(move |this, _, _, cx| {
                    if !this.quotes.remove(&id) {
                        this.quotes.insert(id);
                    }
                    if let Some(design) = this.designed.get(&id) {
                        design.update(cx, |design, cx| design.show_earlier(!shows_quote, cx));
                    }
                    cx.notify();
                }));
            div().flex().child(button)
        });
        let files = self.files(mail, turn, cx);
        let warning = self.warning(mail, turn, cx);
        let invitation = mail.invitation.as_deref().map(|one| self.invitation(mail, one, cx));
        let invitation =
            invitation.or_else(|| mail.guest_answer.as_deref().map(|one| invitation::guest_answer(id, one, cx)));
        // A sheet goes from side to side, but this belongs to the mail like its text.
        let invitation = invitation.map(|one| div().when(is_sheet, |this| this.pl(px(INDENT))).child(one));
        let mail = div().flex().flex_col().gap(px(14.)).py(px(10.)).child(head).child(
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                // It has its own room at the sides.
                .when(!is_sheet, |this| this.pl(px(INDENT)))
                .child(smooth(("warning", turn)).in_gap(px(12.)).children(warning))
                .child(smooth(("invitation", turn)).in_gap(px(12.)).children(invitation))
                .children(design)
                .children(text)
                .when(is_empty, |this| {
                    this.child(div().text_body(&style).text_color(c.text_tertiary).child("This email has no text."))
                })
                .children(files)
                .children(quote_button)
                .child(smooth(SharedString::from(format!("quote-{id}"))).children(quote)),
        );
        match self.at_once.contains(&id) {
            true => mail.into_any_element(),
            false => mail.appears(id).into_any_element(),
        }
    }

    /// Whether there is only a line for it, because somebody read it before.
    fn is_folded(&self, is_last: bool, mail: &Mail) -> bool {
        let is_known = !is_last && !self.were_new.contains(&mail.id);
        self.folded.get(&mail.id).copied().unwrap_or(is_known)
    }

    fn mails(&mut self, thread: &Thread, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let count = thread.mails.len();
        let mut lines = Vec::new();
        // Only those at the beginning are out of the way, and one of them always says what it was about.
        let known =
            thread.mails.iter().enumerate().take_while(|(at, mail)| self.is_folded(*at + 1 == count, mail)).count();
        let hidden = if self.shows_earlier || known <= EARLIER { 0..0 } else { 1..known - 1 };
        for (at, mail) in thread.mails.iter().enumerate() {
            if hidden.contains(&at) {
                if at == hidden.start {
                    let label = format!("{} earlier emails", hidden.len());
                    let show = Button::new("earlier", label).kind(Kind::Subtle).icon(Icon::MoreUpDown).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.shows_earlier = true;
                            cx.notify();
                        }),
                    );
                    lines.push(div().flex().child(show).into_any_element());
                }
                continue;
            }
            let line = match self.is_folded(at + 1 == count, mail) {
                true => self.small(mail, cx),
                false => self.mail(mail, at + 1 < count, count - 1 - at, cx),
            };
            let c = &cx.style().colors;
            lines.push(
                div().when(at > 0, |this| this.border_t_1().border_color(c.divider)).child(line).into_any_element(),
            );
        }
        lines
    }

    fn below(&self, thread: &Thread, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        if let Some(answer) = &self.answer {
            return div()
                .px(px(20.))
                .py(px(16.))
                .rounded(px(14.))
                .bg(c.card)
                .child(answer.clone())
                .appears("answer")
                .into_any_element();
        }
        let is_busy = self.busy == Some(Busy::Answering);
        let mine = self.post.read(cx).addresses();
        let last = thread.mails.iter().rfind(|mail| !mail.is_mine);
        let among =
            last.map_or(0, |mail| mail.to.iter().chain(&mail.cc).filter(|party| !mail::is_mine(party, &mine)).count());
        div()
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .pl(px(INDENT))
            .child(
                Button::new("reply", "Reply")
                    .icon(Icon::Reply)
                    .busy(is_busy)
                    .on_click(cx.listener(|this, _, window, cx| this.begin_answer(false, window, cx))),
            )
            .when(among > 0, |this| {
                this.child(
                    Button::new("reply-all", "Reply all")
                        .icon(Icon::People)
                        .on_click(cx.listener(|this, _, window, cx| this.begin_answer(true, window, cx))),
                )
            })
            .child(
                Button::new("pass-on", "Forward")
                    .icon(Icon::Forward)
                    .on_click(cx.listener(|this, _, window, cx| this.pass_on(window, cx))),
            )
            .into_any_element()
    }
}

impl Render for Reading {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = style.colors.clone();
        let thread = match &self.thread {
            Loaded::Ready(thread) => thread.clone(),
            waiting => {
                let subject = self.subject.clone().map(|subject| div().text_title(&style).child(subject));
                let waiting = waiting.show(cx, |_| div().into_any_element());
                return div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .size_full()
                    .max_w(px(WIDEST))
                    .mx_auto()
                    .px(px(SIDE))
                    .pt(px(4.))
                    .children(subject)
                    .child(waiting);
            }
        };
        let subject = SharedString::from(mail::subject(&thread.line.subject));
        // It is the same for all of them.
        let access = thread.mails.last().map(|mail| {
            let chip = AccessChip::new("mail-access", Named::mail(mail.id), Audience::Private);
            div().flex_none().pt(px(6.)).child(chip)
        });
        let mails = self.mails(&thread, cx);
        let leaving = self.leaving(cx);
        let below = self.below(&thread, cx);
        let letter = self
            .letter
            .as_ref()
            .map(|(_, letter)| div().px(px(16.)).py(px(14.)).rounded(px(14.)).bg(c.subtle_hover).child(letter.clone()));
        let said = self.said.clone().map(|(tone, words)| Notice::new(tone, words));
        let opening = (self.busy == Some(Busy::Opening)).then(|| {
            let ring = progress_ring("opening", px(16.), cx);
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .text_body(&style)
                .text_color(c.text_secondary)
                .child(ring)
                .child("Loading…")
        });
        let leads_to = self.leads_to.clone().map(|to| {
            div()
                .absolute()
                .left(px(12.))
                .bottom(px(12.))
                .max_w(relative(0.8))
                .px(px(10.))
                .py(px(5.))
                .rounded(style.metrics.control_radius)
                .bg(c.on_pane(c.card))
                .border_1()
                .border_color(c.edge)
                .truncate()
                .text_caption(&style)
                .child(to)
        });
        let whole = div().relative().size_full().child(
            div()
                .id(SharedString::from(format!("reading-{}", self.id)))
                .size_full()
                .scrolls()
                .track_scroll(&self.scroll)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .w_full()
                        .max_w(px(WIDEST))
                        .mx_auto()
                        .px(px(SIDE))
                        .pt(px(4.))
                        .pb(px(40.))
                        .child(
                            div()
                                .flex()
                                .items_start()
                                .gap(px(14.))
                                .child(div().flex_1().min_w_0().text_title(&style).child(subject))
                                .children(access),
                        )
                        .child(smooth("states").children(self.states(&thread, cx)))
                        .child(smooth("advice").children(self.advice(&thread, cx)))
                        .children(self.handled.clone())
                        .child(smooth("letter").in_gap(px(12.)).children(letter))
                        .child(smooth("said").in_gap(px(12.)).children(said.map(IntoElement::into_any_element)))
                        .child(smooth("opening").in_gap(px(12.)).children(opening))
                        .children(mails)
                        .children(leaving)
                        .child(div().pt(px(8.)).child(below)),
                ),
        );
        whole.children(leads_to).children(self.viewer.as_ref().map(|(viewer, _)| viewer.clone()))
    }
}
