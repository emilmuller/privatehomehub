//! The whole page: the places on the left, the conversations in one of them, and the one that is open.

use std::{collections::BTreeSet, ops::Range, time::Duration};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, ClickEvent, Context, Div, Entity, FocusHandle, MouseButton, MouseDownEvent, Pixels, Point,
    ScrollStrategy, SharedString, Stateful, Subscription, Task, UniformListScrollHandle, Window, div, point, px,
    uniform_list,
};
use hub_accounts_ui::{service_tile, service_tiles};
use hub_app::{
    Account, HomeAssistant, Loaded, can_undo, failure, gone, keep_in, on_change, online, tint::Tint, words::many,
};
use hub_client::{
    Error, Session,
    protocol::{
        accounts::Service,
        mail::{
            Change, Draft, DraftContent, DraftState, FindThreads, Folder, FolderRole, Kind, Label, Last, Mailbox,
            MailboxState, NewDraft, NewRule, Party, Place, RuleDetails, SendDraft, ThreadLine,
        },
    },
};
use hub_ui::{
    ActiveStyle, AfterClick, AssistantIcon, Button, Edge, Field, Icon, Kind as Look, Notice, Picked, RightClickMenu,
    Segmented, Side, StyledText, Tone, Toolbar, drag_area, high, menu, motion::Rise, open_menu, page_bounds,
    page_width, progress_ring, screen, share_ring, side, side_heading, side_item, side_item_with, side_title, smooth,
    to_go_to, with_list,
};
use jiff::{Timestamp, ZonedDateTime};
use uuid::Uuid;

use crate::{
    ENVELOPE, ENVELOPE_OPEN, MAIL,
    assistant::Assistant,
    composer::{Composer, Done},
    connect::Connect,
    filter::Filter,
    keys::{self, *},
    lines::{self, DraggedMail},
    post::Post,
    reading::{Reading, Wants},
    rules::RuleForm,
    settings::{Settings, Topic, Went},
    words,
};

const PLACES: f32 = 224.;
const LIST: f32 = 372.;
/// With less room, there is either the list or a conversation.
const THREE: f32 = 1020.;
/// Whoever only passes by did not read it.
const SEEN_AFTER: Duration = Duration::from_millis(700);

/// What is beside the places.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Here {
    /// What the assistant does with the mail.
    Assistant,
    In(Place),
    Drafts,
    /// What goes out later.
    Scheduled,
    Settings(Topic),
}

pub struct MailPage {
    post: Entity<Post>,
    here: Here,
    /// Only the mail of this one.
    mailbox: Option<Uuid>,
    list: Loaded<Vec<ThreadLine>>,
    has_more: bool,
    is_loading_more: bool,
    filters: BTreeSet<Filter>,
    /// Counts questions to the hub, so that a late answer does not replace a newer one.
    asked: usize,
    /// Counts the places somebody went to, so that each list comes in anew.
    turn: usize,
    open: Option<Entity<Reading>>,
    _open: Option<Subscription>,
    seen: Option<Task<()>>,
    /// Several at once.
    chosen: BTreeSet<Uuid>,
    /// Where somebody began to pick several.
    anchor: Option<Uuid>,
    /// A mail that begins a conversation.
    writing: Option<Entity<Composer>>,
    _writing: Option<Subscription>,
    /// Those that leave in a moment. If one is stopped, it opens again.
    leaving: Vec<Uuid>,
    search: Entity<InputState>,
    searches: Option<Task<()>>,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
    trouble: Option<SharedString>,
    welcome: Option<Entity<Welcome>>,
    settings: Option<Entity<Settings>>,
    assistant: Entity<Assistant>,
}

impl MailPage {
    /// The page in this window.
    pub fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, Self::new)
    }

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        keys::bind(cx);
        let post = Post::of(cx);
        cx.observe_in(&post, window, |this, _, window, cx| {
            this.hear_of_drafts(window, cx);
            cx.notify();
        })
        .detach();
        on_change(cx, &[hub_client::protocol::mail::MAIL], |this, cx| this.load(cx));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search mail"));
        cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                this.searches = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(120)).await;
                    let _ = this.update(cx, |this, cx| {
                        this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                        this.load(cx);
                    });
                }));
            }
        })
        .detach();
        let assistant = cx.new(Assistant::new);
        cx.observe(&assistant, |_, _, cx| cx.notify()).detach();
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut this = Self {
            post,
            here: Here::In(Place::Inbox(Some(Kind::ForYou))),
            mailbox: None,
            list: Loaded::Loading,
            has_more: false,
            is_loading_more: false,
            filters: BTreeSet::new(),
            asked: 0,
            turn: 0,
            open: None,
            _open: None,
            seen: None,
            chosen: BTreeSet::new(),
            anchor: None,
            writing: None,
            _writing: None,
            leaving: Vec::new(),
            search,
            searches: None,
            scroll: UniformListScrollHandle::new(),
            focus,
            trouble: None,
            welcome: None,
            settings: None,
            assistant,
        };
        this.load(cx);
        this
    }

    // The list

    fn words(&self, cx: &App) -> String {
        self.search.read(cx).value().trim().to_owned()
    }

    /// Where the conversations in the list are. Whoever searches looks everywhere.
    fn place(&self, cx: &App) -> Place {
        match self.here {
            Here::In(place) if self.words(cx).is_empty() => place,
            _ => Place::Everywhere,
        }
    }

    fn find(&self, cx: &App) -> FindThreads {
        let words = [self.words(cx)].into_iter().chain(self.filters.iter().map(|filter| filter.words().to_owned()));
        FindThreads {
            place: self.place(cx),
            mailbox: self.mailbox,
            unread: false,
            words: words.collect::<Vec<_>>().join(" ").trim().to_owned(),
            after: None,
        }
    }

    /// Asks for the list again, as long as somebody has it by now.
    fn load(&mut self, cx: &mut Context<Self>) {
        self.asked += 1;
        let (asked, find, session) = (self.asked, self.find(cx), Account::session(cx));
        let wanted = self.list.ready().map_or(0, Vec::len);
        let answer = online(cx, load(session, find, wanted));
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                if this.asked != asked {
                    return;
                }
                this.is_loading_more = false;
                match answer {
                    Ok((lines, has_more)) => {
                        this.chosen.retain(|id| lines.iter().any(|line| line.id == *id));
                        this.has_more = has_more;
                        this.list = Loaded::Ready(lines);
                    }
                    Err(error) if this.list.ready().is_none() => this.list = Loaded::Failed(failure(&error, cx)),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load_more(&mut self, cx: &mut Context<Self>) {
        let Some(last) = self.list.ready().and_then(|lines| lines.last()) else { return };
        if self.is_loading_more || !self.has_more {
            return;
        }
        self.is_loading_more = true;
        let asked = self.asked;
        let find = FindThreads { after: Some(Last { at: last.at, id: last.id }), ..self.find(cx) };
        let session = Account::session(cx);
        let answer = online(cx, async move { session.mail_threads(&find).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                if this.asked != asked {
                    return;
                }
                this.is_loading_more = false;
                if let (Ok(found), Loaded::Ready(lines)) = (answer, &mut this.list) {
                    lines.extend(found.threads);
                    this.has_more = found.has_more;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_filter(&mut self, filter: Filter, cx: &mut Context<Self>) {
        if !self.filters.remove(&filter) {
            if filter.is_time() {
                self.filters.retain(|other| !other.is_time());
            }
            self.filters.insert(filter);
        }
        self.list = Loaded::Loading;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.load(cx);
        cx.notify();
    }

    fn go_to(&mut self, here: Here, mailbox: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        let is_searching = !self.words(cx).is_empty();
        if self.here == here && self.mailbox == mailbox && !is_searching {
            // Back to the list, where there is only room for one of them.
            self.close(cx);
            return;
        }
        if is_searching {
            self.search.update(cx, |search, cx| search.set_value("", window, cx));
        }
        if here == Here::Assistant {
            self.assistant.update(cx, Assistant::come_back);
        }
        self.here = here;
        self.mailbox = mailbox;
        self.filters.clear();
        self.turn += 1;
        self.list = Loaded::Loading;
        self.has_more = false;
        self.trouble = None;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.close(cx);
        self.focus.focus(window, cx);
        self.load(cx);
        cx.notify();
    }

    // One conversation

    fn close(&mut self, cx: &mut Context<Self>) {
        self.leave(cx);
        self.chosen.clear();
        cx.notify();
    }

    /// Lets go of what is open, with what somebody was writing in it.
    fn leave(&mut self, cx: &mut Context<Self>) {
        if let Some(open) = self.open.take() {
            open.update(cx, |open, cx| open.leave(cx));
        }
        if let Some(writing) = self.writing.take() {
            writing.update(cx, Composer::leave);
        }
        self.seen = None;
    }

    fn show(&mut self, thread: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.anchor = Some(thread);
        self.chosen.clear();
        if self.writing.is_none() && self.open.as_ref().is_some_and(|open| open.read(cx).id == thread) {
            return cx.notify();
        }
        self.leave(cx);
        let open = cx.new(|cx| Reading::new(thread, window, cx));
        self._open = Some(cx.subscribe_in(&open, window, |this, open, wants: &Wants, window, cx| match wants {
            Wants::Change(change) => {
                let id = open.read(cx).id;
                this.change(vec![id], *change, window, cx);
            }
            Wants::Seen => this.see(open.read(cx).id, cx),
            Wants::Sent(draft) => this.leaving.push(*draft),
            Wants::Edit(draft) => this.stop_and_open(*draft, window, cx),
            Wants::SendNow(draft) => this.send_scheduled(*draft, None, cx),
            Wants::Find(words) => this.look_for(words.clone(), window, cx),
            Wants::Rule(who) => RuleForm::begin(who, window, cx),
            Wants::Block(who) => this.block(vec![open.read(cx).id], who.clone(), window, cx),
            Wants::Rules => this.go_to(Here::Settings(Topic::Rules), this.mailbox, window, cx),
        }));
        self.open = Some(open);
        cx.notify();
    }

    /// Everything that a search finds, wherever it is.
    fn look_for(&mut self, words: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        self.go_to(Here::In(Place::Everywhere), self.mailbox, window, cx);
        self.search.update(cx, |search, cx| search.set_value(words, window, cx));
        self.load(cx);
    }

    /// From elsewhere in the app, whatever list is here.
    pub fn show_alone(&mut self, thread: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.show(thread, window, cx);
        self.focus.focus(window, cx);
    }

    /// Somebody reads it, so it is not new any more a moment later.
    fn see(&mut self, thread: Uuid, cx: &mut Context<Self>) {
        self.seen = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEEN_AFTER).await;
            let _ = this.update(cx, |this, cx| {
                if this.open.as_ref().is_some_and(|open| open.read(cx).id == thread) {
                    this.apply(&[thread], Change::Read(true), cx);
                    this.tell(vec![(vec![thread], Change::Read(true))], cx);
                }
            });
        }));
    }

    /// One more of several, or one less.
    fn choose(&mut self, thread: Uuid, cx: &mut Context<Self>) {
        if !self.chosen.remove(&thread) {
            self.chosen.insert(thread);
        }
        self.anchor = Some(thread);
        cx.notify();
    }

    fn choose_open(&mut self, cx: &mut Context<Self>) {
        if let Some(open) = &self.open {
            let id = open.read(cx).id;
            self.choose(id, cx);
        }
    }

    /// Everything that is in the list so far, or nothing if that is how it is.
    fn choose_all(&mut self, cx: &mut Context<Self>) {
        let Some(lines) = self.list.ready() else { return };
        self.chosen = match self.chosen.len() == lines.len() {
            true => BTreeSet::new(),
            false => lines.iter().map(|line| line.id).collect(),
        };
        cx.notify();
    }

    fn click(&mut self, thread: Uuid, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        let keys = event.modifiers();
        if keys.secondary(cx) {
            if self.chosen.is_empty() {
                self.chosen.extend(self.open.as_ref().map(|open| open.read(cx).id));
            }
            if !self.chosen.remove(&thread) {
                self.chosen.insert(thread);
            }
            self.anchor = Some(thread);
        } else if keys.shift {
            let Some(lines) = self.list.ready() else { return };
            let at = |id: Uuid| lines.iter().position(|line| line.id == id);
            let (Some(to), from) = (at(thread), self.anchor.and_then(at)) else { return };
            let from = from.unwrap_or(to);
            self.chosen = lines[from.min(to)..=from.max(to)].iter().map(|line| line.id).collect();
        } else {
            return self.show(thread, window, cx);
        }
        cx.notify();
    }

    fn step(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(lines) = self.list.ready().filter(|lines| !lines.is_empty()) else { return };
        let here = self.open.as_ref().and_then(|open| {
            let id = open.read(cx).id;
            lines.iter().position(|line| line.id == id)
        });
        let to = here.map_or(0, |here| here.saturating_add_signed(by).min(lines.len() - 1));
        let id = lines[to].id;
        self.scroll.scroll_to_item(to, ScrollStrategy::Nearest);
        self.show(id, window, cx);
    }

    // Writing

    pub fn write_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.write_to(None, window, cx);
    }

    /// Begins an email, to somebody if that is known already.
    pub fn write_to(&mut self, to: Option<Party>, window: &mut Window, cx: &mut Context<Self>) {
        // There is nothing to send it from yet.
        if self.post.read(cx).mailboxes.ready().is_some_and(Vec::is_empty) {
            return Connect::ask(window, cx);
        }
        let new = NewDraft { mailbox: self.mailbox, begins: None };
        let session = Account::session(cx);
        let answer = online(cx, async move {
            let draft = session.begin_mail(&new).await?;
            let Some(to) = to else { return Ok(draft) };
            let content = DraftContent { to: vec![to], ..draft.content };
            session.change_mail_draft(draft.id, &content).await
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| match answer {
                Ok(draft) => this.write(draft, true, window, cx),
                Err(error) => {
                    this.trouble = Some(failure(&error, cx));
                    cx.notify();
                }
            })
        })
        .detach();
    }

    fn write(&mut self, draft: Draft, is_new: bool, window: &mut Window, cx: &mut Context<Self>) {
        // An answer stands below what it answers.
        if let Some(thread) = draft.thread {
            self.show(thread, window, cx);
            if let Some(open) = &self.open {
                open.update(cx, |open, cx| {
                    if open.answer.is_none() {
                        open.show_answer(draft, is_new, window, cx);
                    }
                });
            }
            return;
        }
        self.close(cx);
        let writing = cx.new(|cx| Composer::new(draft, is_new, window, cx));
        writing.update(cx, |writing, cx| writing.focus_later(window, cx));
        self._writing = Some(cx.subscribe(&writing, |this, _, done: &Done, cx| {
            match done {
                Done::Written => return,
                Done::Dropped => {}
                Done::Sent(id) => this.leaving.push(*id),
            }
            this.writing = None;
            cx.notify();
        }));
        self.writing = Some(writing);
        cx.notify();
    }

    /// Whoever stops a mail that was about to leave wants to change something in it.
    fn hear_of_drafts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.leaving.is_empty() {
            return;
        }
        let drafts = self.post.read(cx).drafts.clone();
        let find = |id: &Uuid| drafts.iter().find(|draft| draft.id == *id);
        let is_writing = |draft: &&Draft| matches!(draft.state, DraftState::Writing);
        let stopped = self.leaving.iter().filter_map(find).rfind(is_writing).cloned();
        self.leaving.retain(|id| {
            find(id).is_some_and(|draft| matches!(draft.state, DraftState::Waiting { .. } | DraftState::Sending))
        });
        if let Some(draft) = stopped {
            self.write(draft, false, window, cx);
        }
    }

    // Drawing
    fn with_open(&self, cx: &mut Context<Self>, act: impl FnOnce(&mut Reading, &mut Context<Reading>)) {
        if let Some(open) = &self.open {
            open.update(cx, act);
        }
    }

    /// The tools of what is open.
    fn toolbar(&self, is_alone: bool, cx: &mut Context<Self>) -> Toolbar {
        let back = || {
            Button::icon_only("back-to-list", Icon::Back, "Back").on_click(cx.listener(|this, _, _, cx| this.close(cx)))
        };
        let toolbar = match &self.writing {
            Some(_) => Toolbar::new("New email").inner().bare(),
            None => Toolbar::new("").inner().bare(),
        };
        let toolbar = if is_alone { toolbar.lead(back()) } else { toolbar };
        let meant = self.meant(cx);
        if self.writing.is_some() || meant.is_empty() {
            return toolbar;
        }
        let place = self.place(cx);
        let tool = |name: &'static str, icon: Icon, hint: &'static str, change: Change, cx: &mut Context<Self>| {
            Button::icon_only(name, icon, hint).on_click(cx.listener(move |this, _, window, cx| {
                this.change(this.meant(cx), change, window, cx);
            }))
        };
        let line = self.open.as_ref().and_then(|open| open.read(cx).thread.ready()).map(|thread| &thread.line);
        let is_flagged = self.chosen.is_empty() && line.is_some_and(|line| line.flagged);
        let archive = match place {
            Place::Archive | Place::Spam | Place::Trash => {
                tool("to-inbox", ENVELOPE, "Move to inbox", Change::Move(FolderRole::Inbox), cx)
            }
            _ => tool("to-archive", Icon::Archive, "Archive (E)", Change::Move(FolderRole::Archive), cx),
        };
        let trash = (place != Place::Trash)
            .then(|| tool("to-trash", Icon::Delete, "Move to trash (Del)", Change::Move(FolderRole::Trash), cx));
        let flag = match is_flagged {
            true => tool("no-flag", Icon::Named("flag"), "Remove flag (S)", Change::Flag(false), cx),
            false => tool("flag", Icon::Named("flag-it"), "Flag (S)", Change::Flag(true), cx),
        };
        let is_gone = matches!(place, Place::Spam | Place::Trash);
        let snooze = (!is_gone).then(|| {
            Button::icon_only("to-snooze", Icon::Clock, "Snooze (B)").on_click(cx.listener(|this, _, window, cx| {
                this.ask_until(this.meant(cx), window.mouse_position(), window, cx);
            }))
        });
        let label = (!is_gone).then(|| {
            Button::icon_only("to-label", Icon::Named("tag"), "Label (L)").on_click(
                cx.listener(|this, _, window, cx| this.ask_label(this.meant(cx), window.mouse_position(), window, cx)),
            )
        });
        let (options, deeds) = self.deeds(&meant, cx);
        let this = cx.weak_entity();
        let trigger = Button::icon_only("mail-deeds", Icon::More, "More");
        let more = menu("mail-deeds-menu", trigger, Anchor::TopRight, options, move |index, window, cx| {
            let (deed, spot) = (deeds[index].clone(), window.mouse_position());
            let _ = this.update(cx, |this, cx| this.act(this.meant(cx), deed, spot, window, cx));
        });
        let toolbar = toolbar.right(archive).right(div().children(trash)).right(div().children(snooze));
        toolbar.right(div().children(label)).right(flag).right(more)
    }

    fn pane(&self, is_alone: bool, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let body = if let Some(writing) = &self.writing {
            div()
                .id("new-mail")
                .size_full()
                .overflow_y_scroll()
                .child(
                    div().w_full().max_w(px(780.)).mx_auto().px(px(28.)).pt(px(4.)).pb(px(40.)).child(writing.clone()),
                )
                .rise(("writing", writing.entity_id()), 0)
                .into_any_element()
        } else if self.chosen.len() > 1 {
            let words = many(self.chosen.len(), "conversation", "conversations");
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .child(ENVELOPE.size(px(56.)))
                .child(div().text_title(&style).child(words))
                .child(
                    div().text_body(&style).text_color(c.text_secondary).child("Use the buttons above to manage them."),
                )
                .into_any_element()
        } else if let Some(open) = &self.open {
            open.clone().into_any_element()
        } else {
            self.quiet(cx)
        };
        screen(self.toolbar(is_alone, cx), body, cx).into_any_element()
    }

    /// Nothing is open. Says how things are, instead of nothing at all.
    fn quiet(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let counts = self.post.read(cx).counts;
        let title = match (counts.for_you, counts.to_answer) {
            (0, 0) => "You're all caught up".to_owned(),
            (0, _) => "No new mail".into(),
            (1, _) => "1 new email".into(),
            (count, _) => format!("{count} new emails"),
        };
        let note = match counts.to_answer {
            0 => "No emails need a reply.".to_owned(),
            1 => "1 email needs a reply.".into(),
            count => format!("{count} emails need a reply."),
        };
        let answer = (counts.to_answer > 0 && self.here != Here::In(Place::ToAnswer)).then(|| {
            let mailbox = self.mailbox;
            Button::new("see-to-answer", "Show emails").icon(Icon::Reply).on_click(
                cx.listener(move |this, _, window, cx| this.go_to(Here::In(Place::ToAnswer), mailbox, window, cx)),
            )
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .child(AssistantIcon::new("mail-light", px(54.)))
            .child(div().pt(px(12.)).text_title(&style).child(title))
            .child(div().text_body(&style).text_color(c.text_secondary).child(note))
            .children(answer.map(|answer| div().pt(px(6.)).child(answer)))
            .rise("quiet", 0)
            .into_any_element()
    }

    fn settings(&mut self, topic: Topic, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let settings = match &self.settings {
            Some(settings) => settings.clone(),
            None => {
                let settings = cx.new(|cx| Settings::new(window, cx));
                cx.subscribe_in(&settings, window, |this, _, went: &Went, window, cx| match went {
                    Went::To(topic) => this.go_to(Here::Settings(*topic), this.mailbox, window, cx),
                    Went::Find(words) => this.look_for(words.clone(), window, cx),
                })
                .detach();
                self.settings.insert(settings).clone()
            }
        };
        settings.update(cx, |settings, _| settings.topic = topic);
        settings.into_any_element()
    }

    /// There is no mailbox yet.
    fn welcome(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let welcome = self.welcome.get_or_insert_with(|| cx.new(Welcome::new));
        div().size_full().child(welcome.clone()).into_any_element()
    }
}

mod deeds;
mod list;
mod side;
mod welcome;

use welcome::Welcome;

/// The list as far as somebody has it, and at least its beginning.
async fn load(session: Session, find: FindThreads, wanted: usize) -> Result<(Vec<ThreadLine>, bool), Error> {
    /// Somebody who scrolled very far only gets the first part of it anew. The rest comes while they scroll.
    const MOST: usize = 400;
    let mut lines: Vec<ThreadLine> = Vec::new();
    loop {
        let after = lines.last().map(|line| Last { at: line.at, id: line.id });
        let found = session.mail_threads(&FindThreads { after, ..find.clone() }).await?;
        lines.extend(found.threads);
        if !found.has_more || lines.len() >= wanted.min(MOST) {
            return Ok((lines, found.has_more));
        }
    }
}

impl Render for MailPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mailboxes = match &self.post.read(cx).mailboxes {
            Loaded::Ready(mailboxes) => mailboxes.clone(),
            waiting => {
                let waiting = div().p(px(28.)).w_full().child(waiting.show(cx, |_| div().into_any_element()));
                return screen(Toolbar::new(MAIL.name).bare(), waiting, cx);
            }
        };
        if mailboxes.is_empty() {
            return screen(Toolbar::new(MAIL.name).bare(), self.welcome(cx), cx);
        }
        let is_wide = page_width(window, cx) >= px(THREE);
        let is_searching = !self.words(cx).is_empty();
        let whole = match self.here {
            Here::Settings(topic) if !is_searching => Some(self.settings(topic, window, cx)),
            Here::Assistant if !is_searching => Some(self.assistant.clone().into_any_element()),
            _ => None,
        };
        let shows_one = self.open.is_some() || self.writing.is_some() || self.chosen.len() > 1;
        let places = self.places(&mailboxes, window, cx);
        let page = match is_wide {
            // There is no list beside it.
            _ if whole.is_some() && shows_one => self.pane(true, cx),
            _ if whole.is_some() => div().size_full().children(whole).into_any_element(),
            true => {
                let list = self.list(&mailboxes, false, cx);
                side("mail-list", Edge::Left, LIST, list, cx).lay(self.pane(false, cx), cx).into_any_element()
            }
            false if shows_one => self.pane(true, cx),
            false => {
                let pane = cx.style().colors.pane;
                div().size_full().bg(pane).child(self.list(&mailboxes, true, cx)).into_any_element()
            }
        };
        div().size_full().child(with_list(places, page, AfterClick::Goes, window, cx))
    }
}
