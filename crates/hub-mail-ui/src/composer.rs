//! Where people write a mail. What they write is on the hub a moment later, so they can go on with it anywhere.

use std::{path::PathBuf, time::Duration};

use gpui_kit::component::{
    Selectable as _,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    tooltip::Tooltip,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, ClipboardEntry, ClipboardItem, Context, Entity, EventEmitter, ExternalPaths, Focusable,
    Role, SharedString, Subscription, Task, Window, div, px,
};
use hub_app::{Account, AskHub, DraggedFiles, HomeAssistant, ask_files, failure, gone, online, words::size};
use hub_client::{
    Error, Session,
    protocol::{
        calendar::{Calendar, EventDetails},
        mail::{Draft, DraftContent, DraftState, LARGEST_MAIL, Mailbox, ReplyIdea, SendDraft, Wish},
    },
};
use hub_files_ui::{AttachFrom, attach_menu, choose_to_attach};
use hub_ui::{
    ActiveStyle, AssistantIcon, Button, Choice, FileIcon, Icon, Kind, Menu, Notice, Picked, Reachable, StyledText,
    Tone, high, menu, progress_ring, shortcut, smooth,
};
use hub_views::mail;
use jiff::Timestamp;
use uuid::Uuid;

mod below;
mod event;
mod format;
mod leaving;
mod template;

use crate::{
    designed::Designed,
    ideas::ideas,
    post::Post,
    receivers::{Changed, Receivers},
};

/// How long somebody has to stop writing until it goes to the hub.
const PAUSE: Duration = Duration::from_millis(500);
/// What people most often want to say, for a start with a click.
const QUICK: [(&str, &str); 3] = [
    ("Accept", "Yes, gladly. Keep it short."),
    ("Decline", "No, sorry. Friendly and short."),
    ("Ask for time", "I will come back to this in a few days."),
];

/// What the assistant can do with a text that is there, without another word.
const CHANGES: [(&str, &str); 5] = [
    ("Proofread", "Correct the spelling and the grammar, and change nothing else."),
    ("Make shorter", "Say the same in fewer words."),
    ("Add detail", "Say a little more, but only with what is known from the conversation."),
    ("Make friendlier", "Say the same in a friendlier tone."),
    ("Make more formal", "Say the same in a more formal tone."),
];

pub struct Composer {
    pub draft: Draft,
    post: Entity<Post>,
    to: Entity<Receivers>,
    cc: Entity<Receivers>,
    bcc: Entity<Receivers>,
    /// Most mails need neither copies nor a subject for an answer.
    shows_more: bool,
    subject: Entity<InputState>,
    text: Entity<TextareaState>,
    /// What the assistant should say.
    wish: Entity<InputState>,
    /// What was there before the assistant wrote.
    before: Option<Before>,
    is_writing: bool,
    is_sending: bool,
    /// Files on their way to the hub.
    coming: Vec<SharedString>,
    /// Waits for a pause.
    saves: Option<Task<()>>,
    /// What the hub has.
    saved: DraftContent,
    /// It was begun here, and nobody wrote anything yet.
    is_untouched: bool,
    /// Somebody deleted it.
    is_gone: bool,
    /// It was among the drafts of the hub, so once it is not any more, it was deleted or sent somewhere else.
    is_known: bool,
    /// When it comes back to the inbox if nobody answers.
    remind_at: Option<Timestamp>,
    /// Replies that would fit what it answers.
    ideas: Vec<ReplyIdea>,
    /// Those that take events, once there is one.
    calendars: Vec<Calendar>,
    /// The bar with the buttons for formatting is there, and which of them are on where somebody writes.
    shows_formats: bool,
    formats_on: [bool; 6],
    /// The mail that goes out below the text, from the first time that somebody wants to see it.
    original: Option<Entity<Designed>>,
    shows_original: bool,
    is_original_missing: bool,
    trouble: Option<SharedString>,
    _changes: Vec<Subscription>,
}

pub enum Done {
    /// It leaves in a moment.
    Sent(Uuid),
    /// Nobody wants it any more.
    Dropped(Uuid),
    /// The assistant wrote in it, so it is as long as it will be for now.
    Written,
}

impl EventEmitter<Done> for Composer {}

/// What the line for the assistant asks for: a mail to begin with, or changes to the one that is there.
fn words_to_ask(text: &str, is_answer: bool) -> &'static str {
    match (text.trim().is_empty(), is_answer) {
        (false, _) => "What should change?",
        (true, true) => "What do you want to reply?",
        (true, false) => "What should the email say?",
    }
}

struct Before {
    text: SharedString,
    event: Option<EventDetails>,
}

impl Composer {
    /// `is_new` says that nobody wrote anything in it yet.
    pub fn new(draft: Draft, is_new: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let content = draft.content.clone();
        let receivers = |label, chosen: &[_], window: &mut Window, cx: &mut Context<Self>| {
            let chosen = chosen.to_vec();
            cx.new(|cx| Receivers::new(label, chosen, window, cx))
        };
        let to = receivers("To", &content.to, window, cx);
        let cc = receivers("Cc", &content.cc, window, cx);
        let bcc = receivers("Bcc", &content.bcc, window, cx);
        let is_answer = draft.thread.is_some();
        let subject = cx.new(|cx| InputState::new(window, cx).placeholder("Subject"));
        subject.update(cx, |state, cx| state.set_value(content.subject.clone(), window, cx));
        let text = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(if is_answer { 5 } else { 12 }, 400)
                .placeholder("Write your message")
        });
        text.update(cx, |state, cx| state.set_value(content.text.clone(), window, cx));
        let asks = words_to_ask(&content.text, is_answer);
        let wish = cx.new(|cx| InputState::new(window, cx).placeholder(asks));
        let post = Post::of(cx);
        let mut changes: Vec<Subscription> = [&to, &cc, &bcc]
            .map(|one| cx.subscribe(one, |this: &mut Self, _, _: &Changed, cx| this.save_soon(cx)))
            .into();
        changes.push(cx.subscribe(&subject, |this, _, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                this.save_soon(cx);
            }
        }));
        changes.push(cx.subscribe_in(&text, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                this.draw_formats(cx);
                this.ask_for_words(window, cx);
                this.save_soon(cx);
            }
            InputEvent::PressEnter { secondary: true, .. } => this.send(window, cx),
            InputEvent::PressEnter { .. } => this.go_on_with_list(window, cx),
            _ => {}
        }));
        changes.push(cx.observe(&text, |this, _, cx| this.look_at_selection(cx)));
        changes.push(cx.subscribe_in(&wish, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => {
                let words = this.wish.read(cx).value().trim().to_owned();
                this.have_written(&words, this.before(cx), window, cx);
            }
            _ => cx.notify(),
        }));
        changes.push(cx.observe_in(&post, window, |this, _, window, cx| this.hear(window, cx)));
        let trouble = match &draft.state {
            DraftState::Failed { reason } => Some(format!("This email wasn't sent. {reason}").into()),
            _ => None,
        };
        let mut this = Self {
            shows_more: !content.cc.is_empty() || !content.bcc.is_empty(),
            post,
            to,
            cc,
            bcc,
            subject,
            text,
            wish,
            before: None,
            is_writing: false,
            is_sending: false,
            coming: Vec::new(),
            saves: None,
            saved: content,
            is_untouched: is_new,
            is_gone: false,
            is_known: false,
            remind_at: draft.remind_at,
            ideas: Vec::new(),
            calendars: Vec::new(),
            shows_formats: false,
            formats_on: [false; 6],
            original: None,
            shows_original: false,
            is_original_missing: false,
            draft,
            trouble,
            _changes: changes,
        };
        this.draw_formats(cx);
        this.look_for_calendars(cx);
        this
    }

    /// Before somebody wrote anything, they can choose one of these.
    pub fn suggest(&mut self, ideas: Vec<ReplyIdea>, cx: &mut Context<Self>) {
        self.ideas = ideas;
        cx.notify();
    }

    /// Once it is drawn.
    pub fn focus_later(&self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        window.defer(cx, move |window, cx| drop(this.update(cx, |this, cx| this.focus(window, cx))));
    }

    /// Goes to the first thing that is missing.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        if self.to.read(cx).chosen().is_empty() {
            self.to.focus_handle(cx).focus(window, cx);
        } else if self.subject.read(cx).value().is_empty() {
            self.subject.focus_handle(cx).focus(window, cx);
        } else {
            self.text.update(cx, |text, cx| text.focus(window, cx));
        }
    }

    fn content(&self, cx: &App) -> DraftContent {
        DraftContent {
            mailbox: self.draft.content.mailbox,
            to: self.to.read(cx).chosen().to_vec(),
            cc: self.cc.read(cx).chosen().to_vec(),
            bcc: self.bcc.read(cx).chosen().to_vec(),
            subject: self.subject.read(cx).value().to_string(),
            text: self.text.read(cx).value().to_string(),
            signs: self.draft.content.signs,
            quotes: self.draft.content.quotes,
            event: self.draft.content.event.clone(),
            answer: self.draft.content.answer,
            tells: self.draft.content.tells,
        }
    }

    /// Somebody may write it on another device or in another program, or the assistant does in a talk about it.
    fn hear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let post = self.post.read(cx);
        let Some(draft) = post.drafts.iter().find(|draft| draft.id == self.draft.id).cloned() else {
            return self.is_nowhere(cx);
        };
        self.is_known = true;
        if self.draft.is_synced != draft.is_synced && self.draft.changed_at == draft.changed_at {
            self.draft.is_synced = draft.is_synced;
            cx.notify();
        }
        let is_newer = draft.changed_at > self.draft.changed_at;
        // What somebody writes at this moment wins.
        if !is_newer || self.saves.is_some() || self.is_writing || self.content(cx) != self.saved {
            return;
        }
        self.put(draft, window, cx);
    }

    /// It is not among the drafts any more. What somebody writes at this moment stays until they are done.
    fn is_nowhere(&mut self, cx: &mut Context<Self>) {
        let is_busy = self.saves.is_some() || self.is_writing || self.is_sending || self.content(cx) != self.saved;
        if !self.is_known || self.is_gone || is_busy {
            return;
        }
        let id = self.draft.id;
        self.let_go();
        let back = async move |session: Session| session.restore_mail_draft(id).await.map(drop);
        gone("This draft was deleted or sent elsewhere", back, cx);
        cx.emit(Done::Dropped(id));
    }

    fn put(&mut self, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        let content = draft.content.clone();
        self.saved = content.clone();
        self.draft = draft;
        self.look_for_calendars(cx);
        self.to.update(cx, |to, cx| to.set(content.to, cx));
        self.cc.update(cx, |cc, cx| cc.set(content.cc, cx));
        self.bcc.update(cx, |bcc, cx| bcc.set(content.bcc, cx));
        if self.subject.read(cx).value() != content.subject {
            self.subject.update(cx, |state, cx| state.set_value(content.subject, window, cx));
        }
        if self.text.read(cx).value() != content.text {
            self.text.update(cx, |state, cx| state.set_value(content.text, window, cx));
            self.draw_formats(cx);
        }
        cx.notify();
    }

    fn save_soon(&mut self, cx: &mut Context<Self>) {
        let content = self.content(cx);
        if content == self.saved {
            return;
        }
        self.is_untouched = false;
        self.trouble = None;
        self.saves = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let Ok(saved) = this.update(cx, |this, cx| this.save(cx)) else { return };
            let answer = saved.await;
            let _ = this.update(cx, |this, cx| {
                this.saves = None;
                if let Err(error) = answer {
                    this.trouble = Some(failure(&error, cx));
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Brings what is there to the hub, if it does not have it yet.
    fn save(&mut self, cx: &mut Context<Self>) -> Task<Result<(), Error>> {
        let content = self.content(cx);
        if content == self.saved {
            return Task::ready(Ok(()));
        }
        let (session, id, sent) = (Account::session(cx), self.draft.id, content.clone());
        let answer = online(cx, async move { session.change_mail_draft(id, &sent).await });
        cx.spawn(async move |this, cx| {
            let draft = answer.await?;
            let _ = this.update(cx, |this, _| {
                this.saved = content;
                // Somebody may have changed it meanwhile.
                let event = this.draft.content.event.take();
                this.draft = draft;
                this.draft.content.event = event;
            });
            Ok(())
        })
    }

    /// Something that works on what is on the hub, and gives the draft back as it is then.
    fn work<F>(
        &mut self,
        call: impl FnOnce(Session, Uuid) -> F + 'static,
        done: impl FnOnce(&mut Self, Result<Draft, Error>, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) where
        F: Future<Output = Result<Draft, Error>> + Send + 'static,
    {
        self.trouble = None;
        self.saves = None;
        let saved = self.save(cx);
        let (session, id) = (Account::session(cx), self.draft.id);
        cx.spawn_in(window, async move |this, cx| {
            let answer = match saved.await {
                Ok(()) => cx.update(|_, cx| online(cx, call(session, id)))?.await,
                Err(error) => Err(error),
            };
            this.update_in(cx, |this, window, cx| {
                done(this, answer, window, cx);
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn before(&self, cx: &App) -> Before {
        Before { text: self.text.read(cx).value(), event: self.draft.content.event.clone() }
    }

    /// `words` say what the mail should say, and `before` is what somebody can go back to.
    fn have_written(&mut self, words: &str, before: Before, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_writing {
            return;
        }
        self.is_writing = true;
        let wish = Wish { words: words.to_owned() };
        let call = async move |session: Session, id| session.write_mail(id, &wish).await;
        let done = |this: &mut Self, answer, window: &mut Window, cx: &mut Context<Self>| {
            this.is_writing = false;
            match answer {
                Ok(draft) => {
                    this.is_untouched = false;
                    this.before = Some(before);
                    this.put(draft, window, cx);
                    this.ask_for_words(window, cx);
                    this.wish.update(cx, |wish, cx| wish.set_value("", window, cx));
                    this.text.update(cx, |text, cx| text.focus(window, cx));
                    cx.emit(Done::Written);
                }
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
        };
        self.work(call, done, window, cx);
    }

    fn ask_for_words(&self, window: &mut Window, cx: &mut Context<Self>) {
        let words = words_to_ask(&self.text.read(cx).value(), self.draft.thread.is_some());
        self.wish.update(cx, |wish, cx| wish.set_placeholder(words, window, cx));
    }

    fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(before) = self.before.take() {
            self.text.update(cx, |text, cx| text.set_value(before.text, window, cx));
            self.draft.content.event = before.event;
            self.draw_formats(cx);
            self.ask_for_words(window, cx);
            self.save_soon(cx);
        }
    }

    /// Nobody has to be asked, because it can be taken back. What was never saved is saved first, so that it comes back as
    /// it was.
    fn discard(&mut self, cx: &mut Context<Self>) {
        let id = self.draft.id;
        if self.text.read(cx).value().trim().is_empty() && self.draft.files.is_empty() {
            let session = Account::session(cx);
            online(cx, async move { session.remove_mail_draft(id).await }).detach();
            // A frame can still hold it when the hub says that the draft is gone, which is no news then.
            self.let_go();
        } else {
            let (saved, post) = (self.save(cx), self.post.clone());
            cx.spawn(async move |_, cx| {
                // Without its last words is better than not at all.
                let _ = saved.await;
                cx.update(|cx| post.update(cx, |post, cx| post.delete_drafts(vec![id], cx)));
            })
            .detach();
        }
        self.let_go();
        cx.emit(Done::Dropped(id));
    }

    /// Somebody deleted it, so nothing has to be saved any more.
    pub fn let_go(&mut self) {
        self.saves = None;
        self.is_gone = true;
    }

    /// Somebody goes elsewhere. What they wrote stays, and what is empty does not.
    pub fn leave(&mut self, cx: &mut Context<Self>) {
        if self.is_gone {
            return;
        }
        if self.is_untouched && !self.is_writing && self.draft.files.is_empty() && self.coming.is_empty() {
            let (session, id) = (Account::session(cx), self.draft.id);
            online(cx, async move { session.remove_mail_draft(id).await }).detach();
            // A frame can still hold it when the hub says that the draft is gone, which is no news then.
            self.let_go();
        } else {
            self.save(cx).detach();
        }
    }

    // Files

    fn attach_button(&self, cx: &mut Context<Self>) -> Menu {
        let this = cx.weak_entity();
        let attach = Button::icon_only("attach-button", Icon::Attach, "Attach photos or files");
        attach_menu("attach", attach, Anchor::BottomLeft, move |from, window, cx| {
            let _ = this.update(cx, |this, cx| match from {
                AttachFrom::Photos => this.choose_photos(window, cx),
                AttachFrom::ThisComputer => this.choose_files(window, cx),
            });
        })
    }

    fn choose_photos(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let take = move |files: &DraggedFiles, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.drop_from_hub(files, cx));
        };
        choose_to_attach(take, window, cx);
    }

    fn choose_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = ask_files("Attach files", None, window);
        cx.spawn(async move |this, cx| {
            let paths = chosen.await;
            this.update(cx, |this, cx| this.add_files(paths, cx))
        })
        .detach();
    }

    pub fn add_files(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        for path in paths.into_iter().filter(|path| path.is_file()) {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let is_too_large = path.metadata().is_ok_and(|about| about.len() > LARGEST_MAIL);
            if is_too_large {
                let most = size(LARGEST_MAIL.cast_signed());
                self.trouble =
                    Some(format!("“{name}” is too large to send by email. Most services allow up to {most}.").into());
                cx.notify();
                continue;
            }
            self.bring(
                name.clone(),
                async move |session: Session, id| {
                    let content = hub_disk::read(&path).await.map_err(|error| Error::Disk(error.into()))?;
                    session.attach_to_mail(id, &name, "application/octet-stream", content).await
                },
                cx,
            );
        }
    }

    fn bring<F>(&mut self, name: String, call: impl FnOnce(Session, Uuid) -> F + 'static, cx: &mut Context<Self>)
    where
        F: Future<Output = Result<Draft, Error>> + Send + 'static,
    {
        let name = SharedString::from(name);
        self.coming.push(name.clone());
        self.is_untouched = false;
        cx.ask(call(Account::session(cx), self.draft.id), move |this, answer, cx| {
            if let Some(at) = this.coming.iter().position(|one| *one == name) {
                this.coming.remove(at);
            }
            match answer {
                Ok(draft) => this.take_files(draft),
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        })
        .detach();
        cx.notify();
    }

    /// Somebody may have gone on writing in the meantime, so only the files are news.
    fn take_files(&mut self, draft: Draft) {
        self.draft.files = draft.files;
        self.draft.changed_at = self.draft.changed_at.max(draft.changed_at);
    }

    fn remove_file(&mut self, index: u32, cx: &mut Context<Self>) {
        let (session, id) = (Account::session(cx), self.draft.id);
        cx.ask(async move { session.detach_from_mail(id, index).await }, |this, answer, cx| {
            match answer {
                Ok(draft) => this.take_files(draft),
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        })
        .detach();
    }

    fn paste(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        let mut found = false;
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(image) => {
                    let mime = image.format.mime_type();
                    let name = format!("Picture.{}", mime.rsplit('/').next().unwrap_or("png"));
                    let content = image.bytes.clone();
                    let call = {
                        let name = name.clone();
                        async move |session: Session, id| session.attach_to_mail(id, &name, mime, content).await
                    };
                    self.bring(name, call, cx);
                    found = true;
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    self.add_files(paths.paths().to_vec(), cx);
                    found = true;
                }
                _ => {}
            }
        }
        found
    }

    fn drop_from_hub(&mut self, files: &DraggedFiles, cx: &mut Context<Self>) {
        for &file in files.ids.iter() {
            let call = async move |session: Session, id| session.attach_hub_file(id, file).await;
            self.bring("From your hub's files".into(), call, cx);
        }
    }

    // Drawing

    /// Who has it by now: in a few words, and in a sentence for whoever points at them.
    fn where_it_is(&self, cx: &App) -> (String, String) {
        let post = self.post.read(cx);
        // An invitation or the answer to one is nothing that another program could go on with.
        let mailbox = post.mailbox(self.draft.content.mailbox).filter(|_| !self.draft.content.is_for_calendars());
        let Some(mailbox) = mailbox else {
            return ("Saved on your hub".into(), "This draft is only on your hub.".into());
        };
        let service = mail::service(mailbox);
        match (self.draft.is_synced, mailbox.details.syncs_drafts) {
            (true, _) => (
                "Saved and synced".into(),
                format!("This draft is on your hub and synced with {service}. You can continue it in other apps."),
            ),
            (false, true) => (
                "Saved on your hub".into(),
                format!("Your hub syncs drafts with {service} a few seconds after you stop writing."),
            ),
            (false, false) => (
                "Saved on your hub".into(),
                "This draft is only on your hub, because Sync drafts is off for this mailbox.".into(),
            ),
        }
    }

    fn line(content: impl IntoElement, cx: &App) -> gpui_kit::Div {
        let c = &cx.style().colors;
        div().flex().items_start().w_full().min_h(px(36.)).border_b_1().border_color(c.divider).child(content)
    }

    fn head(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let mailboxes: Vec<Mailbox> = self.post.read(cx).mailboxes.ready().cloned().unwrap_or_default();
        let from = (mailboxes.len() > 1).then(|| {
            let options = mailboxes.iter().map(|mailbox| mailbox.address.clone().into()).collect();
            let here = mailboxes.iter().position(|mailbox| mailbox.id == self.draft.content.mailbox);
            let this = cx.weak_entity();
            let pick = move |index: usize, _: &mut Window, cx: &mut App| {
                let id = mailboxes[index].id;
                let _ = this.update(cx, |this, cx| {
                    this.draft.content.mailbox = id;
                    this.save_soon(cx);
                });
            };
            Self::line(
                div()
                    .flex()
                    .flex_1()
                    .items_center()
                    .gap(px(8.))
                    .py(px(3.))
                    .child(div().w(px(40.)).text_body(&style).text_color(style.colors.text_secondary).child("From"))
                    .child(Choice::new("from", options, here).width(px(280.)).on_pick(pick)),
                cx,
            )
        });
        let more = (!self.shows_more).then(|| {
            Button::new("more-receivers", "Add Cc or Bcc").kind(Kind::Subtle).on_click(cx.listener(
                |this, _, window, cx| {
                    this.shows_more = true;
                    this.cc.focus_handle(cx).focus(window, cx);
                    cx.notify();
                },
            ))
        });
        let subject = Input::new(&self.subject)
            .appearance(false)
            .bordered(false)
            .focus_bordered(false)
            .aria_label("Subject")
            .px(px(0.))
            .py(px(0.))
            .text_color(c.text)
            .letters(style.metrics.subtitle);
        let copies = self
            .shows_more
            .then(|| div().child(Self::line(self.cc.clone(), cx)).child(Self::line(self.bcc.clone(), cx)));
        div()
            .flex()
            .flex_col()
            .children(from)
            .child(Self::line(self.to.clone(), cx).children(more))
            .child(smooth("copies").children(copies))
            .child(Self::line(div().flex().flex_1().items_center().h(high(40.)).child(subject), cx))
            .into_any_element()
    }

    /// Where the assistant gets told what to say. It doesn't help with a mailbox that it has no access to.
    fn helper(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.post.read(cx).mailbox(self.draft.content.mailbox).is_some_and(|one| !one.details.assistant) {
            return None;
        }
        let style = cx.style();
        let c = &style.colors;
        let has_words = !self.wish.read(cx).value().trim().is_empty();
        let has_text = !self.text.read(cx).value().trim().is_empty();
        let input = Input::new(&self.wish)
            .appearance(false)
            .bordered(false)
            .focus_bordered(false)
            .aria_label("Describe what to write")
            .px(px(0.))
            .py(px(0.))
            .text_color(c.text)
            .letters(style.metrics.body);
        let write = match has_text && !has_words {
            // What people want most often once something is there.
            true => {
                let options = CHANGES.iter().map(|(name, _)| Picked::from(*name)).collect();
                let this = cx.weak_entity();
                let button = Button::new("rewrite", "Rewrite").opens_menu();
                menu("rewrite-menu", button, Anchor::TopRight, options, move |index, window, cx| {
                    let words = CHANGES[index].1;
                    let _ = this.update(cx, |this, cx| this.have_written(words, this.before(cx), window, cx));
                })
                .into_any_element()
            }
            false => Button::new("write", if has_text { "Rewrite" } else { "Write" })
                .kind(if has_words { Kind::Primary } else { Kind::Standard })
                .on_click(cx.listener(|this, _, window, cx| {
                    let words = this.wish.read(cx).value().trim().to_owned();
                    this.have_written(&words, this.before(cx), window, cx);
                }))
                .into_any_element(),
        };
        // Whoever passes something on has nobody to answer.
        let answers = self.draft.thread.is_some() && !self.draft.content.to.is_empty();
        let quick = (answers && !has_text && !self.is_writing).then(|| {
            let chips = if self.ideas.is_empty() {
                let chips = QUICK.iter().enumerate().map(|(index, (label, words))| {
                    Button::new(("quick", index), *label).on_click(cx.listener(move |this, _, window, cx| {
                        this.have_written(words, this.before(cx), window, cx);
                    }))
                });
                div().flex().flex_wrap().gap(px(6.)).children(chips.collect::<Vec<_>>()).into_any_element()
            } else {
                let this = cx.weak_entity();
                let pick = move |idea: &ReplyIdea, window: &mut Window, cx: &mut App| {
                    let _ = this.update(cx, |this, cx| this.take(idea, window, cx));
                };
                ideas("quick", &self.ideas, pick, cx)
            };
            div().pl(px(32.)).pb(px(10.)).child(chips)
        });
        let line = match self.is_writing {
            true => div()
                .flex_1()
                .text_body(&style)
                .text_color(c.text_secondary)
                .child(format!("{} is writing…", HomeAssistant::begins(cx)))
                .into_any_element(),
            false => div().flex().flex_1().min_w_0().items_center().child(input).into_any_element(),
        };
        let helper = div()
            .flex()
            .flex_col()
            .px(px(10.))
            .rounded(px(12.))
            .bg(c.subtle_hover)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .h(high(46.))
                    .child(AssistantIcon::new("helper", px(22.)).working(self.is_writing))
                    .child(line)
                    .when(!self.is_writing, |this| this.child(write)),
            )
            .child(smooth("quick-answers").children(quick));
        Some(helper.into_any_element())
    }

    fn files(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.draft.files.is_empty() && self.coming.is_empty() {
            return None;
        }
        let style = cx.style();
        let c = &style.colors;
        let chip = || {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .h(high(34.))
                .max_w(px(300.))
                .px(px(10.))
                .rounded(style.metrics.control_radius)
                .bg(c.control)
                .border_1()
                .border_color(c.control_border)
                .text_body(&style)
        };
        let there = self.draft.files.iter().map(|file| {
            let index = file.index;
            let remove = div()
                .id(("remove-file", index as usize))
                .role(Role::Button)
                .aria_label(format!("Remove {}", file.name))
                .rounded_full()
                .p(px(4.))
                .hover(|this| this.bg(c.subtle_pressed))
                .child(Icon::Close.size(px(10.)))
                .reachable(cx)
                .on_click(cx.listener(move |this, _, _, cx| this.remove_file(index, cx)));
            chip()
                .child(FileIcon::of(&file.name).size(px(18.)))
                .child(div().min_w_0().truncate().child(file.name.clone()))
                .child(div().flex_none().text_caption(&style).child(size(file.size.cast_signed())))
                .child(remove)
        });
        let coming = self.coming.iter().enumerate().map(|(index, name)| {
            chip()
                .child(progress_ring(("coming", index), px(16.), cx))
                .child(div().min_w_0().truncate().child(name.clone()))
        });
        let all: Vec<_> = there.chain(coming).collect();
        Some(div().flex().flex_wrap().gap(px(8.)).children(all).into_any_element())
    }
}

impl Render for Composer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let this = cx.weak_entity();
        let text = Textarea::new(&self.text)
            .appearance(false)
            .bordered(false)
            .aria_label("Message")
            .on_paste(move |item, _, cx| this.update(cx, |this, cx| this.paste(item, cx)).unwrap_or(false))
            .px(px(0.))
            .py(px(0.))
            .text_reading(&style);
        let by_ai = (self.draft.by_ai && self.before.is_some()).then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(Icon::Assistant.size(px(14.)))
                .child(div().flex_1().text_caption(&style).child(match self.draft.thread {
                    Some(_) => "The AI read this conversation and when you're busy. Check the text before you send it.",
                    None => "The AI read your request and when you're busy. Check the text before you send it.",
                }))
                .child(
                    Button::new("as-before", "Undo")
                        .kind(Kind::Subtle)
                        .icon(Icon::Undo)
                        .on_click(cx.listener(|this, _, window, cx| this.go_back(window, cx))),
                )
        });
        let (state, more) = match (self.saves.is_some(), self.is_untouched) {
            (true, _) => ("Saving…".to_owned(), String::new()),
            (_, true) => Default::default(),
            _ => self.where_it_is(cx),
        };
        let styled = self.draft.is_styled.then(|| {
            Notice::new(Tone::Info, "Formatted in another app")
                .text("Some of the formatting can't be shown here. It stays in the email unless you edit the text.")
        });
        let bar = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                Button::new("send", "Send")
                    .primary()
                    .large()
                    .icon(Icon::Send)
                    .hint(shortcut("Ctrl+Enter"))
                    .busy(self.is_sending)
                    .on_click(cx.listener(|this, _, window, cx| this.send(window, cx))),
            )
            .child(self.send_later_button(cx))
            .child(
                Button::icon_only("formatting", Icon::Named("format"), "Formatting")
                    .selected(self.shows_formats)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.shows_formats = !this.shows_formats;
                        this.look_at_selection(cx);
                        cx.notify();
                    })),
            )
            .child(self.attach_button(cx))
            .child(self.templates_button(cx))
            .child(self.remind_button(cx))
            .child(
                div().flex().flex_1().min_w_0().child(
                    div()
                        .id("state")
                        .min_w_0()
                        .truncate()
                        .text_caption(&style)
                        .text_color(c.text_tertiary)
                        .child(state)
                        .when(!more.is_empty(), |this| {
                            this.tooltip(move |window, cx| Tooltip::new(more.clone()).build(window, cx))
                        }),
                ),
            )
            .child(
                Button::icon_only("discard", Icon::Delete, "Delete draft")
                    .on_click(cx.listener(|this, _, _, cx| this.discard(cx))),
            );
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, words));
        // Where it has a page to itself. A click there goes on writing as well.
        let rest = div().id("rest").flex_grow(1.).cursor_text().on_click(cx.listener(|this, _, window, cx| {
            this.text.update(cx, |text, cx| text.focus(window, cx));
        }));
        div()
            .id("composer")
            .flex()
            .flex_col()
            .flex_grow(1.)
            .gap(px(12.))
            .w_full()
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.add_files(paths.paths().to_vec(), cx);
            }))
            .on_drop(cx.listener(|this, files: &DraggedFiles, _, cx| this.drop_from_hub(files, cx)))
            .child(self.head(cx))
            .children(self.helper(cx))
            .child(self.with_format_keys(text, cx))
            .child(smooth("signature").in_gap(px(12.)).children(self.signature(cx)))
            .child(rest.mt(px(-12.)))
            .child(smooth("original").in_gap(px(12.)).children(self.original(cx)))
            .child(smooth("left-out").in_gap(px(12.)).children(self.left_out(cx)))
            .child(smooth("styled").in_gap(px(12.)).children(styled))
            .child(smooth("by-ai").in_gap(px(12.)).children(by_ai))
            .children(self.answers(cx))
            .child(smooth("event").in_gap(px(12.)).children(self.event(cx)))
            .child(smooth("files").in_gap(px(12.)).children(self.files(cx)))
            .child(smooth("reminder").in_gap(px(12.)).children(self.reminder(cx)))
            .child(smooth("trouble").in_gap(px(12.)).children(trouble))
            .child(smooth("formats").in_gap(px(12.)).children(self.format_bar(cx)))
            .child(bar)
    }
}
