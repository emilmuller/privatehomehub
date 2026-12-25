//! One conversation: what the assistant says about it, every mail in it, and the answer somebody writes.

use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use gpui_kit::component::{
    text::{TextView, TextViewState},
    tooltip::Tooltip,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, ClipboardItem, Context, Entity, EventEmitter, Role, ScrollHandle, SharedString,
    StyleRefinement, Subscription, Task, Window, div, px, relative,
};
use hub_app::{Account, HomePeople, Loaded, failure, on_change, online, open, words::ago, words::size};
use hub_chat_ui::{days::short_time, links::safe_links, look};
use hub_client::{
    Error, Session,
    protocol::{
        Audience, Destination,
        mail::{Begins, Change, Draft, DraftState, Mail, MailFile, NewDraft, Party, Thread, Unsubscribe},
        notices::{Thing, ThingKind},
        papers::Paper,
    },
};
use hub_papers_ui::Suggestions;
use hub_ui::{
    ActiveStyle, AssistantIcon, Avatar, Button, FileIcon, Icon, Kind, Notice, Picked, StyledText, Sure, Tone, menu,
    motion::Rise, progress_ring, smooth,
};
use jiff::{Timestamp, ToSpan, ZonedDateTime};
use uuid::Uuid;

use crate::{
    composer::{Composer, Done},
    designed::{Designed, Did, trackers_said, whole},
    labels,
    post::Post,
    when, words,
};

/// Lines of text are easier to follow when they are not longer than this.
const WIDEST: f32 = 780.;
/// More earlier mails than this are behind one line.
const EARLIER: usize = 3;

pub struct Reading {
    pub id: Uuid,
    pub thread: Loaded<Thread>,
    post: Entity<Post>,
    /// What the mails say, laid out.
    texts: HashMap<(Uuid, bool), Entity<TextViewState>>,
    /// Those that somebody designed, as they should look.
    designed: HashMap<Uuid, Entity<Designed>>,
    /// Those that are shown as they were designed, or not, because somebody wanted it like that.
    chosen: HashMap<Uuid, bool>,
    /// Where the link leads that the pointer is over.
    leads_to: Option<SharedString>,
    /// The mails that are folded, or not, because somebody clicked them.
    folded: HashMap<Uuid, bool>,
    /// Those that were new when somebody came here.
    were_new: HashSet<Uuid>,
    /// Those whose earlier mails are in view.
    quotes: HashSet<Uuid>,
    shows_earlier: bool,
    pub answer: Option<Entity<Composer>>,
    _answers: Option<Subscription>,
    scroll: ScrollHandle,
    /// What the hub does at the moment.
    busy: Option<Busy>,
    said: Option<(Tone, SharedString)>,
    /// What the hub would add because of it, once it has read it like a letter.
    letter: Option<(Uuid, Entity<Suggestions>)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Busy {
    Remembering,
    Stopping,
    Answering,
    Opening,
}

/// What the page has to do about it.
pub enum Wants {
    Change(Change),
    /// Its mails have been seen.
    Seen,
    Sent(Uuid),
    /// Something that waits for its time should not leave after all, because somebody wants to change it.
    Edit(Uuid),
    SendNow(Uuid),
    /// To what a search finds.
    Find(SharedString),
    /// Makes a rule for them.
    Rule(Party),
    Block(Party),
    /// To the rules that there are.
    Rules,
}

impl EventEmitter<Wants> for Reading {}

impl Reading {
    pub fn new(id: Uuid, window: &mut Window, cx: &mut Context<Self>) -> Self {
        on_change(cx, &[hub_client::protocol::mail::MAIL], |this, cx| this.load(cx));
        on_change(cx, &["papers"], |this, cx| this.find_letter(cx));
        let post = Post::of(cx);
        // Somebody began an answer before.
        let begun = post.read(cx).open_drafts().find(|draft| draft.thread == Some(id)).cloned();
        let mut this = Self {
            id,
            thread: Loaded::Loading,
            post,
            texts: HashMap::new(),
            designed: HashMap::new(),
            chosen: HashMap::new(),
            leads_to: None,
            folded: HashMap::new(),
            were_new: HashSet::new(),
            quotes: HashSet::new(),
            shows_earlier: false,
            answer: None,
            _answers: None,
            scroll: ScrollHandle::new(),
            busy: None,
            said: None,
            letter: None,
        };
        this.load(cx);
        this.find_letter(cx);
        if let Some(draft) = begun {
            this.show_answer(draft, false, window, cx);
        }
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let (session, id) = (Account::session(cx), self.id);
        let answer = online(cx, async move { session.mail_thread(id).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(thread) => {
                        let new = thread.mails.iter().filter(|mail| mail.unread).map(|mail| mail.id);
                        this.were_new.extend(new);
                        if thread.line.unread {
                            cx.emit(Wants::Seen);
                        }
                        // Whoever came here from a search may have named one of its mails.
                        this.id = thread.line.id;
                        this.thread = Loaded::Ready(thread);
                    }
                    Err(error) => {
                        let words = failure(&error, cx);
                        if this.thread.ready().is_none() {
                            this.thread = Loaded::Failed(words);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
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

    pub fn pass_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(last) = self.thread.ready().and_then(|thread| thread.mails.last()).map(|mail| mail.id) else { return };
        self.begin(Begins::PassOn(last), window, cx);
    }

    fn last(&self, _: &App) -> Option<Uuid> {
        let mails = &self.thread.ready()?.mails;
        mails.iter().rfind(|mail| !mail.is_mine).or(mails.last()).map(|mail| mail.id)
    }

    pub fn show_answer(&mut self, draft: Draft, is_new: bool, window: &mut Window, cx: &mut Context<Self>) {
        let answer = cx.new(|cx| Composer::new(draft, is_new, window, cx));
        self._answers = Some(cx.subscribe_in(&answer, window, |this, _, done: &Done, window, cx| {
            match done {
                Done::Written => return this.show_end(window, cx),
                Done::Dropped => {}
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

    /// Somebody goes to another conversation.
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

    fn open_file(&mut self, mail: Uuid, file: &MailFile, window: &Window, cx: &mut Context<Self>) {
        if !open::can_open(&file.name) {
            return self.save_file(mail, file, window, cx);
        }
        let (session, index) = (Account::session(cx), file.index);
        let fetch = async move |path: std::path::PathBuf| {
            let content = session.mail_file(mail, index).await?;
            tokio::fs::write(path, content).await.map_err(|error| Error::Disk(error.into()))
        };
        // Each file of a mail has a place of its own.
        let id = Uuid::from_u128(mail.as_u128() ^ (u128::from(index) + 1));
        self.open(id, &file.name, fetch, cx);
    }

    fn open<F>(
        &mut self,
        id: Uuid,
        name: &str,
        fetch: impl FnOnce(std::path::PathBuf) -> F + Send + 'static,
        cx: &mut Context<Self>,
    ) where
        F: Future<Output = Result<(), Error>> + Send + 'static,
    {
        let opened = open::open(id, name, fetch, cx);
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

    fn save_file(&mut self, mail: Uuid, file: &MailFile, _: &Window, cx: &mut Context<Self>) {
        let home = std::env::home_dir().unwrap_or_default();
        let folder = Some(home.join("Downloads")).filter(|folder| folder.is_dir()).unwrap_or(home);
        let asked = cx.prompt_for_new_path(&folder, Some(&open::safe_name(&file.name)));
        let (session, index, name) = (Account::session(cx), file.index, file.name.clone());
        cx.spawn(async move |this, cx| {
            let Some(path) = asked.await.ok().and_then(Result::ok).flatten() else { return };
            let Ok(saved) = this.update(cx, |_, cx| {
                online(cx, async move {
                    let content = session.mail_file(mail, index).await?;
                    tokio::fs::write(path, content).await.map_err(|error| Error::Disk(error.into()))
                })
            }) else {
                return;
            };
            let saved = saved.await;
            let _ = this.update(cx, |this, cx| {
                this.said = Some(match saved {
                    Ok(()) => (Tone::Success, format!("Downloaded {name}").into()),
                    Err(error) => (Tone::Critical, failure(&error, cx)),
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn keep_file(&mut self, mail: Uuid, file: &MailFile, window: &mut Window, cx: &mut Context<Self>) {
        let index = file.index;
        let to = Destination { space: Audience::Private, parent: None };
        let done = |this: &mut Self, file: hub_client::protocol::File, _: &mut Window, _: &mut Context<Self>| {
            this.said = Some((Tone::Success, format!("Saved “{}” to your files.", file.name).into()));
        };
        self.ask(Busy::Opening, async move |session| session.keep_mail_file(mail, index, &to).await, done, window, cx);
    }

    // Drawing

    /// What a mail says. It is laid out once, and can be selected.
    fn text(&mut self, mail: Uuid, is_quote: bool, text: &str, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let state =
            self.texts.entry((mail, is_quote)).or_insert_with(|| cx.new(|cx| TextViewState::markdown(text, cx)));
        let ink = if is_quote { style.colors.text_secondary } else { style.colors.text };
        safe_links(TextView::new(state))
            .selectable(true)
            .style(look::markdown(&style, cx))
            .text_size(look::text_size(&style))
            .line_height(look::line_height(&style))
            .text_color(ink)
            .list_style(StyleRefinement::default().text_color(ink.opacity(0.75)))
            .into_any_element()
    }

    fn shows_design(&self, mail: &Mail) -> bool {
        mail.has_page && self.chosen.get(&mail.id).copied().unwrap_or(mail.is_designed)
    }

    /// A mail as it was designed, which is drawn from the first time that somebody sees it.
    fn design(&mut self, mail: Uuid, cx: &mut Context<Self>) -> Entity<Designed> {
        if let Some(known) = self.designed.get(&mail) {
            return known.clone();
        }
        let designed = cx.new(|cx| Designed::new(mail, cx));
        cx.subscribe(&designed, move |this, _, did: &Did, cx| {
            match did {
                Did::Failed => drop(this.chosen.insert(mail, false)),
                Did::Over(to) => this.leads_to = to.clone(),
            }
            cx.notify();
        })
        .detach();
        self.designed.insert(mail, designed.clone());
        designed
    }

    fn avatar(name: &str, size: f32, cx: &App) -> Avatar {
        Avatar::new(name.to_owned()).of(HomePeople::called(name, cx)).size(px(size))
    }

    /// The light of the assistant with what it says, and what it can do about it.
    fn advice(&self, thread: &Thread, cx: &mut Context<Self>) -> Option<AnyElement> {
        let style = cx.style();
        let c = &style.colors;
        let line = &thread.line;
        let is_busy = |what| self.busy == Some(what);
        let mut deeds: Vec<AnyElement> = Vec::new();
        if line.to_answer && self.answer.is_none() {
            let answer = Button::new("answer", "Reply")
                .icon(Icon::Reply)
                .busy(is_busy(Busy::Answering))
                .on_click(cx.listener(|this, _, window, cx| this.begin_answer(false, window, cx)));
            let done = Button::new("no-answer", "Doesn't need a reply")
                .kind(Kind::Subtle)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(Wants::Change(Change::ToAnswer(false)))));
            deeds.extend([answer.into_any_element(), done.into_any_element()]);
        }
        if line.to_remember {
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
        if line.gist.is_none() && deeds.is_empty() {
            return None;
        }
        let has_words = line.gist.is_some();
        let words = line.gist.clone().map(|gist| {
            div().flex_1().min_w_0().pt(px(1.)).text_body(&style).text_size(look::text_size(&style)).child(gist)
        });
        let deeds = (!deeds.is_empty())
            .then(|| div().flex().flex_wrap().gap(px(8.)).when(has_words, |this| this.pl(px(36.))).children(deeds));
        let light = has_words.then(|| AssistantIcon::new("advice", px(22.)).working(self.busy.is_some()));
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .px(px(16.))
                .py(px(14.))
                .rounded(px(14.))
                .bg(c.subtle_hover)
                .child(div().flex().items_start().gap(px(14.)).children(light).children(words))
                .children(deeds)
                .rise(SharedString::from(format!("advice-{}", self.id)), 0)
                .into_any_element(),
        )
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
                .gap(px(6.))
                .text_body(&style)
                .text_color(c.text_secondary)
                .child(icon.size(px(16.)))
                .child(words)
                .children(undo)
                .into_any_element()
        };
        if let Some(until) = line.snoozed_until {
            let words = format!("Snoozed until {}", when::said_of(until));
            chips.push(state(Icon::Clock, words, Some(("Unsnooze", Change::Snooze(None)))));
        }
        if line.muted {
            let words = "New emails here skip the inbox".to_owned();
            chips.push(state(Icon::Named("mute"), words, Some(("Unmute", Change::Mute(false)))));
        }
        if thread.rule.is_some() {
            let rules = Button::new("its-rule", "Sorted by a rule")
                .kind(Kind::Subtle)
                .icon(Icon::Named("filter"))
                .on_click(cx.listener(|_, _, _, cx| cx.emit(Wants::Rules)));
            chips.push(rules.into_any_element());
        }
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
            .h(px(46.))
            .px(px(12.))
            .mx(px(-12.))
            .rounded(style.metrics.card_radius)
            .hover(|this| this.bg(c.subtle_hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.folded.insert(id, false);
                cx.notify();
            }))
            .child(Self::avatar(mail.from.called(), 28., cx))
            .child(div().flex_none().text_strong(&style).child(name.to_owned()))
            .child(div().flex_1().min_w_0().truncate().text_body(&style).text_color(c.text_secondary).child(beginning))
            .child(div().flex_none().text_caption(&style).child(short_time(mail.at, &ZonedDateTime::now())))
            .into_any_element()
    }

    /// The answers that are on their way out. They stand where they will be in a moment.
    fn leaving(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let style = cx.style();
        let c = &style.colors;
        let post = self.post.read(cx);
        let name = cx.global::<Account>().me.person.name.clone();
        let drafts = post.drafts.iter().filter(|draft| draft.thread == Some(self.id));
        let drafts = drafts.filter(|draft| matches!(draft.state, DraftState::Waiting { .. } | DraftState::Sending));
        let soon = Timestamp::now() + 30.seconds();
        let show = |draft: &Draft| {
            let id = draft.id;
            let state = match draft.state {
                DraftState::Waiting { until } if until > soon => {
                    let edit = Button::new(("edit-scheduled", id.as_u64_pair().1), "Edit")
                        .kind(Kind::Subtle)
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(Wants::Edit(id))));
                    let now = Button::new(("send-scheduled", id.as_u64_pair().1), "Send now")
                        .kind(Kind::Subtle)
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(Wants::SendNow(id))));
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(Icon::Clock.size(px(14.)).text_color(c.accent_text))
                        .child(
                            div()
                                .pr(px(6.))
                                .text_caption(&style)
                                .text_color(c.accent_text)
                                .child(format!("Scheduled for {}", when::said_of(until))),
                        )
                        .child(edit)
                        .child(now)
                }
                _ => div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(progress_ring(("leaving", id.as_u64_pair().1), px(12.), cx))
                    .child(div().text_caption(&style).child("Sending")),
            };
            div()
                .flex()
                .gap(px(12.))
                .py(px(16.))
                .border_t_1()
                .border_color(c.divider)
                .child(Self::avatar(&name, 38., cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(div().flex_1().text_strong(&style).child("You"))
                                .child(state),
                        )
                        .child(
                            div()
                                .pt(px(8.))
                                .text_body(&style)
                                .line_height(px(24.))
                                .text_color(c.text_secondary)
                                .child(hub_format::to_plain(draft.content.text.trim())),
                        ),
                )
                .rise("leaving", 0)
                .into_any_element()
        };
        drafts.map(show).collect()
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
                Deed::Find => cx.emit(Wants::Find(format!("from:{}", from.address).into())),
                Deed::Copy => cx.write_to_clipboard(ClipboardItem::new_string(from.address)),
                Deed::Rule => cx.emit(Wants::Rule(from)),
                Deed::Block => cx.emit(Wants::Block(from)),
                Deed::Design(shows) => {
                    this.chosen.insert(id, shows);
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

    fn mail(&mut self, mail: &Mail, can_fold: bool, turn: usize, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = style.colors.clone();
        let id = mail.id;
        let mine = self.post.read(cx).addresses();
        let name = if mail.is_mine { "You".to_owned() } else { mail.from.called().to_owned() };
        let to = words::receivers(&mail.to, &mail.cc, &mine);
        // Whoever pretends to be somebody else has another address.
        let shows_address = !mail.is_mine && !mail.from.name.is_empty();
        let more = self.more(mail, &name, turn, cx);
        let design = self.shows_design(mail).then(|| self.design(id, cx));
        let trackers = design.as_ref().and_then(|design| trackers_said(design.read(cx).trackers())).map(|words| {
            div()
                .id(("trackers", turn))
                .flex_none()
                .child(Icon::Shield.size(px(15.)).text_color(c.text_tertiary))
                .tooltip(move |window, cx| Tooltip::new(words.clone()).build(window, cx))
        });
        let head = div()
            .id(("mail-head", turn))
            .flex()
            .items_center()
            .gap(px(12.))
            .when(can_fold, |this| {
                this.on_click(cx.listener(move |this, _, _, cx| {
                    this.folded.insert(id, true);
                    cx.notify();
                }))
            })
            .child(Self::avatar(mail.from.called(), 38., cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(8.))
                            .child(div().flex_none().max_w_full().truncate().text_strong(&style).child(name))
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
                    .child(div().truncate().text_caption(&style).child(to)),
            )
            .child(div().flex_none().text_caption(&style).child(hub_app::words::capital(&ago(mail.at))))
            .children(trackers)
            .child(more);
        let text = (design.is_none() && !mail.text.trim().is_empty()).then(|| self.text(id, false, &mail.text, cx));
        let is_empty = text.is_none() && design.is_none() && mail.files.is_empty();
        let shows_quote = self.quotes.contains(&id);
        let quote = shows_quote.then(|| {
            let quoted = self.text(id, true, &mail.quoted, cx);
            div().pl(px(14.)).border_l_2().border_color(c.divider).child(quoted)
        });
        // What somebody designed has everything in it already.
        let quote_button = (!mail.quoted.is_empty() && design.is_none()).then(|| {
            let name = if shows_quote { "Hide quoted text" } else { "Show quoted text" };
            let button =
                Button::icon_only(("quote", turn), Icon::More, name).on_click(cx.listener(move |this, _, _, cx| {
                    if !this.quotes.remove(&id) {
                        this.quotes.insert(id);
                    }
                    cx.notify();
                }));
            div().flex().child(button)
        });
        let files = (!mail.files.is_empty()).then(|| {
            let files: Vec<_> = mail.files.iter().map(|file| self.file(id, turn, file, cx)).collect();
            div().flex().flex_wrap().gap(px(10.)).children(files)
        });
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .py(px(10.))
            .child(head)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    // It has its own room at the sides.
                    .when(design.is_none(), |this| this.pl(px(50.)))
                    .children(design)
                    .children(text)
                    .when(is_empty, |this| {
                        this.child(div().text_body(&style).text_color(c.text_tertiary).child("This email has no text."))
                    })
                    .children(files)
                    .children(quote_button)
                    .child(smooth(SharedString::from(format!("quote-{id}"))).children(quote)),
            )
            .rise(id, turn)
            .into_any_element()
    }

    fn file(&self, mail: Uuid, turn: usize, file: &MailFile, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let id = SharedString::from(format!("file-{turn}-{}", file.index));
        let is_program = open::is_program(&file.name);
        let options =
            vec![Picked::from("Save to your files").icon(Icon::Folder), Picked::from("Download").icon(Icon::Download)];
        let (this, this_file) = (cx.weak_entity(), file.clone());
        let more = Button::icon_only(SharedString::from(format!("{id}-more")), Icon::ChevronDown, "Save");
        let more = menu(
            SharedString::from(format!("{id}-menu")),
            more,
            Anchor::TopRight,
            options,
            move |index, window, cx| {
                let _ = this.update(cx, |this, cx| match index {
                    0 => this.keep_file(mail, &this_file, window, cx),
                    _ => this.save_file(mail, &this_file, window, cx),
                });
            },
        );
        let opens = file.clone();
        let note = match is_program {
            true => format!("Program, {}. Only download it if you trust the sender", size(file.size.cast_signed())),
            false => size(file.size.cast_signed()),
        };
        div()
            .flex()
            .items_center()
            .pr(px(4.))
            .rounded(style.metrics.card_radius)
            .bg(c.card)
            .border_1()
            .border_color(c.card_border)
            .child(
                div()
                    .id(id)
                    .role(Role::Button)
                    .aria_label(format!("Open {}", file.name))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .max_w(px(280.))
                    .pl(px(12.))
                    .pr(px(6.))
                    .py(px(9.))
                    .on_click(cx.listener(move |this, _, window, cx| this.open_file(mail, &opens, window, cx)))
                    .child(FileIcon::of(&file.name).size(px(26.)))
                    .child(
                        div()
                            .min_w_0()
                            .child(div().truncate().text_body(&style).child(file.name.clone()))
                            .child(div().text_caption(&style).child(note)),
                    ),
            )
            .child(more)
            .into_any_element()
    }

    fn mails(&mut self, thread: &Thread, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let count = thread.mails.len();
        let mut lines = Vec::new();
        let is_folded = |this: &Self, at: usize, mail: &Mail| {
            let is_known = at + 1 < count && !this.were_new.contains(&mail.id);
            this.folded.get(&mail.id).copied().unwrap_or(is_known)
        };
        // Only those at the beginning are out of the way, and one of them always says what it was about.
        let known = thread.mails.iter().enumerate().take_while(|(at, mail)| is_folded(self, *at, mail)).count();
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
            let line = match is_folded(self, at, mail) {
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
                .border_1()
                .border_color(c.card_border)
                .child(answer.clone())
                .rise("answer", 0)
                .into_any_element();
        }
        let is_busy = self.busy == Some(Busy::Answering);
        let mine = self.post.read(cx).addresses();
        let last = thread.mails.iter().rfind(|mail| !mail.is_mine);
        let among =
            last.map_or(0, |mail| mail.to.iter().chain(&mail.cc).filter(|party| !words::is_mine(party, &mine)).count());
        div()
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .pl(px(50.))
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
            waiting => return div().size_full().p(px(28.)).child(waiting.show(cx, |_| div().into_any_element())),
        };
        let subject = words::subject(&thread.line.subject);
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
                .border_color(c.card_border)
                .truncate()
                .text_caption(&style)
                .child(to)
        });
        let whole = div().relative().size_full().child(
            div()
                .id(SharedString::from(format!("reading-{}", self.id)))
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .w_full()
                        .max_w(px(WIDEST))
                        .mx_auto()
                        .px(px(28.))
                        .pt(px(4.))
                        .pb(px(40.))
                        .child(div().text_title(&style).child(subject))
                        .child(smooth("states").children(self.states(&thread, cx)))
                        .child(smooth("advice").children(self.advice(&thread, cx)))
                        .child(smooth("letter").in_gap(px(12.)).children(letter))
                        .child(smooth("said").in_gap(px(12.)).children(said.map(IntoElement::into_any_element)))
                        .child(smooth("opening").in_gap(px(12.)).children(opening))
                        .children(mails)
                        .children(leaving)
                        .child(div().pt(px(8.)).child(below)),
                ),
        );
        whole.children(leads_to)
    }
}
