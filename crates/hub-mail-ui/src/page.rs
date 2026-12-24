//! The whole page: the places on the left, the conversations in one of them, and the one that is open.

use std::{collections::BTreeSet, ops::Range, time::Duration};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, ClickEvent, Context, Entity, FocusHandle, Global, KeyBinding, MouseButton, MouseDownEvent,
    ScrollStrategy, SharedString, Subscription, Task, UniformListScrollHandle, Window, actions, div, px, uniform_list,
};
use hub_accounts_ui::{service_tile, service_tiles};
use hub_app::{Account, Loaded, can_undo, failure, gone, keep_in, on_change, online, words::many};
use hub_client::{
    Error, Session,
    protocol::{
        accounts::Service,
        mail::{
            Change, Draft, DraftState, FindThreads, Folder, FolderRole, Kind, Last, Mailbox, MailboxState, NewDraft,
            Place, ThreadLine,
        },
    },
};
use hub_ui::{
    ActiveStyle, AfterClick, Button, Edge, Field, Icon, Kind as Look, Light, Notice, Picked, Segmented, StyledText,
    Tone, Toolbar, drag_area, menu, motion::Rise, open_menu, page_width, progress_ring, screen, share_ring, side,
    side_heading, side_item, side_item_with, side_title, smooth, to_go_to, with_list,
};
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::{
    ENVELOPE, MAIL,
    composer::{Composer, Done},
    connect::Connect,
    lines,
    post::Post,
    reading::{Reading, Wants},
    words,
};

actions!(mail, [Next, Before, Archive, Trash, Answer, AnswerAll, PassOn, Flag, Unread, Seek, Write, LetGo]);

/// Around the list, and not around anything to type in: most of these are single letters.
const KEYS: &str = "MailList";
const PLACES: f32 = 224.;
const LIST: f32 = 372.;
/// With less room, there is either the list or a conversation.
const THREE: f32 = 1020.;
/// Whoever only passes by did not read it.
const SEEN_AFTER: Duration = Duration::from_millis(700);

/// What is in the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Here {
    In(Place),
    Drafts,
}

pub struct MailPage {
    post: Entity<Post>,
    here: Here,
    /// Only the mail of this one.
    mailbox: Option<Uuid>,
    list: Loaded<Vec<ThreadLine>>,
    has_more: bool,
    is_loading_more: bool,
    only_unread: bool,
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
}

impl MailPage {
    /// The page in this window.
    pub fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, Self::new)
    }

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        bind_keys(cx);
        let post = Post::of(cx);
        cx.observe_in(&post, window, |this, _, window, cx| {
            this.hear_of_drafts(window, cx);
            cx.notify();
        })
        .detach();
        on_change(cx, &[hub_client::protocol::mail::MAIL], |this, cx| this.load(cx));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search all your mail"));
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
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut this = Self {
            post,
            here: Here::In(Place::Inbox(Some(Kind::ForYou))),
            mailbox: None,
            list: Loaded::Loading,
            has_more: false,
            is_loading_more: false,
            only_unread: false,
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
        let words = self.words(cx);
        FindThreads {
            place: self.place(cx),
            mailbox: self.mailbox,
            unread: self.only_unread && words.is_empty(),
            words,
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
        self.here = here;
        self.mailbox = mailbox;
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
        }));
        self.open = Some(open);
        cx.notify();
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

    // Changes

    /// Those that a key or a button is about.
    fn meant(&self, cx: &App) -> Vec<Uuid> {
        match self.chosen.is_empty() {
            true => self.open.iter().map(|open| open.read(cx).id).collect(),
            false => self.chosen.iter().copied().collect(),
        }
    }

    fn line(&self, id: Uuid) -> Option<&ThreadLine> {
        self.list.ready()?.iter().find(|line| line.id == id)
    }

    fn change(&mut self, threads: Vec<Uuid>, change: Change, window: &mut Window, cx: &mut Context<Self>) {
        if threads.is_empty() {
            return;
        }
        self.trouble = None;
        let place = self.place(cx);
        let session = Account::session(cx);
        // What takes it back has to be known before anything changes.
        let back = self.back(&threads, change);
        let finds_folders = back.is_none();
        let back = online(cx, {
            let (session, threads) = (session.clone(), threads.clone());
            async move {
                match back {
                    Some(back) => Ok(back),
                    None => folders_of(session, threads, place).await,
                }
            }
        });
        let next = self.next_after(&threads, place, change, cx);
        self.apply(&threads, change, cx);
        if let Some(next) = next {
            match next {
                Some(next) => self.show(next, window, cx),
                None => self.close(cx),
            }
        }
        let is_done = words::done(change, threads.len());
        cx.spawn(async move |this, cx| {
            // Nobody should wait for that, but it has to come first.
            let back = back.await.unwrap_or_default();
            let answer = this.update(cx, |_, cx| online(cx, async move { session.change_mail(threads, change).await }));
            let Ok(answer) = answer else { return };
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(()) if back.is_empty() && finds_folders => {}
                    Ok(()) => {
                        let undo = async move |session: Session| tell(session, back).await;
                        match is_done {
                            Some(words) => gone(words, undo, cx),
                            None => can_undo(undo, cx),
                        }
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                // Also if it did not work: then everything is where it was.
                this.load(cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn tell(&self, changes: Vec<(Vec<Uuid>, Change)>, cx: &mut Context<Self>) {
        let answer = online(cx, tell(Account::session(cx), changes));
        cx.spawn(async move |this, cx| {
            if let Err(error) = answer.await {
                let _ = this.update(cx, |this, cx| {
                    this.trouble = Some(failure(&error, cx));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// What takes a change back, if that can be said without asking the hub.
    fn back(&self, threads: &[Uuid], change: Change) -> Option<Vec<(Vec<Uuid>, Change)>> {
        // Those that were not like that before.
        let others = |is_so: fn(&ThreadLine) -> bool, on: bool| {
            let changed = |id: &&Uuid| self.line(**id).is_none_or(|line| is_so(line) != on);
            threads.iter().filter(changed).copied().collect::<Vec<_>>()
        };
        Some(match change {
            Change::Read(on) => vec![(others(|line| !line.unread, on), Change::Read(!on))],
            Change::Flag(on) => vec![(others(|line| line.flagged, on), Change::Flag(!on))],
            Change::ToAnswer(on) => vec![(others(|line| line.to_answer, on), Change::ToAnswer(!on))],
            Change::Sort(_) => {
                threads.iter().filter_map(|id| Some((vec![*id], Change::Sort(self.line(*id)?.kind)))).collect()
            }
            Change::Move(_) | Change::MoveTo(_) => return None,
        })
    }

    /// What to show once these are gone from the list: the one behind them, or the one before. Nothing changes if they
    /// stay, or if something else is open.
    fn next_after(&self, threads: &[Uuid], place: Place, change: Change, cx: &App) -> Option<Option<Uuid>> {
        let open = self.open.as_ref()?.read(cx).id;
        if !words::leaves(place, change) || !(threads.contains(&open) || !self.chosen.is_empty()) {
            return None;
        }
        // Where there is no list next to it, somebody goes back to it.
        let lines = self.list.ready()?;
        let at = lines.iter().position(|line| threads.contains(&line.id))?;
        let stays = |line: &&ThreadLine| !threads.contains(&line.id);
        Some(lines[at..].iter().find(stays).or(lines[..at].iter().rfind(stays)).map(|line| line.id))
    }

    /// Shows it at once. The hub says the same a moment later.
    fn apply(&mut self, threads: &[Uuid], change: Change, cx: &mut Context<Self>) {
        let place = self.place(cx);
        self.chosen.clear();
        // An answer that is on its way knows nothing of this yet.
        self.asked += 1;
        self.is_loading_more = false;
        let alter = |line: &mut ThreadLine| match change {
            Change::Read(on) => line.unread = !on,
            Change::Flag(on) => line.flagged = on,
            Change::ToAnswer(on) => line.to_answer = on,
            Change::Sort(kind) => line.kind = kind,
            Change::Move(_) | Change::MoveTo(_) => {}
        };
        if let Loaded::Ready(lines) = &mut self.list {
            lines.iter_mut().filter(|line| threads.contains(&line.id)).for_each(alter);
            if words::leaves(place, change) {
                lines.retain(|line| !threads.contains(&line.id));
            }
        }
        if let Some(open) = self.open.clone().filter(|open| threads.contains(&open.read(cx).id)) {
            open.update(cx, |open, cx| {
                if let Loaded::Ready(thread) = &mut open.thread {
                    alter(&mut thread.line);
                }
                cx.notify();
            });
        }
        cx.notify();
    }

    fn toggle(
        &mut self,
        what: fn(&ThreadLine) -> bool,
        to: fn(bool) -> Change,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let meant = self.meant(cx);
        let all = meant.iter().all(|id| self.line(*id).is_some_and(what));
        self.change(meant, to(!all), window, cx);
    }

    // Writing

    pub fn write_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // There is nothing to send it from yet.
        if self.post.read(cx).mailboxes.ready().is_some_and(Vec::is_empty) {
            return Connect::ask(window, cx);
        }
        let new = NewDraft { mailbox: self.mailbox, begins: None };
        let session = Account::session(cx);
        let answer = online(cx, async move { session.begin_mail(&new).await });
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

    fn places(&self, mailboxes: &[Mailbox], window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let post = self.post.read(cx);
        let (counts, drafts) = (post.counts, post.open_drafts().count());
        let is_searching = !self.words(cx).is_empty();
        let number = |count: u32| Some(count).filter(|count| *count > 0).map(|count| count.to_string().into());
        let item = |place: Place, count: Option<SharedString>, cx: &mut Context<Self>| {
            let (name, icon) = words::place(place);
            let is_here = match (self.here, place) {
                (Here::In(Place::Inbox(_)), Place::Inbox(_)) => !is_searching,
                (here, place) => here == Here::In(place) && !is_searching,
            };
            let mailbox = self.mailbox;
            side_item(name, icon, name, count, is_here, cx).on_click(cx.listener(move |this, _, window, cx| {
                this.go_to(Here::In(place), mailbox, window, cx);
            }))
        };
        let mailbox = self.mailbox;
        let is_drafts = self.here == Here::Drafts && !is_searching;
        let drafts = side_item("Drafts", Icon::Edit, "Drafts", number(drafts as u32), is_drafts, cx)
            .on_click(cx.listener(move |this, _, window, cx| this.go_to(Here::Drafts, mailbox, window, cx)));
        let write = Button::icon_only("write", Icon::Compose, "Write a mail")
            .on_click(cx.listener(|this, _, window, cx| this.write_new(window, cx)));
        let main = [
            item(Place::Inbox(Some(Kind::ForYou)), number(counts.for_you), cx),
            item(Place::ToAnswer, number(counts.to_answer), cx),
            item(Place::Flagged, None, cx),
            drafts,
            item(Place::Sent, None, cx),
            item(Place::Archive, None, cx),
            item(Place::Spam, None, cx),
            item(Place::Trash, None, cx),
        ];
        let boxes: Vec<_> = mailboxes.iter().map(|mailbox| self.mailbox(mailbox, mailboxes.len() > 1, cx)).collect();
        // The folders of the one that is picked, or of the only one.
        let picked = match mailboxes {
            [only] => Some(only),
            _ => mailboxes.iter().find(|mailbox| Some(mailbox.id) == self.mailbox),
        };
        let folders = picked.map(|mailbox| {
            let own = mailbox.folders.iter().filter(|folder| folder.role.is_none());
            own.map(|folder| self.folder(folder, is_searching, cx)).collect::<Vec<_>>()
        });
        let folders = folders.filter(|folders| !folders.is_empty());
        let add = side_item("add-mailbox", Icon::Add, "Add a mailbox", None, false, cx)
            .on_click(|_, window, cx| Connect::ask(window, cx));
        let content = div().size_full().flex().flex_col().child(side_title(MAIL.name, write, window, cx)).child(
            div()
                .id("mail-places")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(6.))
                .pb(px(8.))
                .flex()
                .flex_col()
                .gap(px(1.))
                .children(main)
                .child(
                    smooth("folders")
                        .in_gap(px(1.))
                        .children(folders.map(|folders| div().child(side_heading("Folders", cx)).children(folders))),
                )
                .child(side_heading(if mailboxes.len() > 1 { "Mailboxes" } else { "Mailbox" }, cx))
                .children(boxes)
                .child(add),
        );
        side("mail-places", Edge::Left, PLACES, content, cx).into_any_element()
    }

    fn folder(&self, folder: &Folder, is_searching: bool, cx: &mut Context<Self>) -> AnyElement {
        let place = Here::In(Place::Folder(folder.id));
        let count = Some(folder.unread).filter(|count| *count > 0).map(|count| count.to_string().into());
        let mailbox = self.mailbox;
        let is_here = self.here == place && !is_searching;
        side_item(folder.id, Icon::Folder, folder.name.clone(), count, is_here, cx)
            .on_click(cx.listener(move |this, _, window, cx| this.go_to(place, mailbox, window, cx)))
            .into_any_element()
    }

    /// A click on one of several shows only its mail, and another click everything again.
    fn mailbox(&self, mailbox: &Mailbox, is_one_of_many: bool, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let is_here = is_one_of_many && self.mailbox == Some(mailbox.id);
        let id = mailbox.id;
        let state = match &mailbox.state {
            MailboxState::Current => None,
            MailboxState::Fetching { done, all } => {
                let share = if *all == 0 { 0. } else { *done as f32 / *all as f32 };
                Some(share_ring(share, px(14.), c.accent).into_any_element())
            }
            MailboxState::SignIn { .. } | MailboxState::Trouble { .. } => {
                Some(Icon::Warning.size(px(14.)).text_color(c.waiting_text).into_any_element())
            }
        };
        let front = div().flex_none().child(service_tile(&mailbox.service, px(16.), cx));
        let settings = mailbox.clone();
        let look = Button::icon_only(("mailbox", id.as_u64_pair().1), Icon::More, "About this mailbox").on_click(
            move |_, window, cx| {
                cx.stop_propagation();
                Connect::look_at(settings.clone(), false, window, cx);
            },
        );
        let about = mailbox.clone();
        side_item_with(id, front, mailbox.address.clone(), None, is_here, cx)
            .pr(px(2.))
            .children(state)
            .child(look)
            .on_click(cx.listener(move |this, _, window, cx| {
                if !is_one_of_many {
                    return Connect::look_at(about.clone(), false, window, cx);
                }
                let mailbox = (this.mailbox != Some(id)).then_some(id);
                // Its folders are not in the others.
                let here = match this.here {
                    Here::In(Place::Folder(_)) => Here::In(Place::Inbox(Some(Kind::ForYou))),
                    here => here,
                };
                this.go_to(here, mailbox, window, cx);
            }))
            .into_any_element()
    }

    /// What the hub needs somebody for, above everything.
    fn needs(&self, mailboxes: &[Mailbox], cx: &mut Context<Self>) -> Vec<AnyElement> {
        let needs = mailboxes.iter().filter_map(|mailbox| {
            let (title, reason, signs_in) = match &mailbox.state {
                MailboxState::SignIn { reason } => ("does not let your hub in any more", reason, true),
                MailboxState::Trouble { reason } => ("cannot be reached at the moment", reason, false),
                _ => return None,
            };
            let about = mailbox.clone();
            let notice = Notice::new(Tone::Caution, format!("{} {title}", mailbox.address)).text(reason.clone()).when(
                signs_in,
                |this| {
                    this.child(
                        div().pt(px(8.)).flex().child(
                            Button::new("again", "Sign in again")
                                .on_click(move |_, window, cx| Connect::look_at(about.clone(), true, window, cx)),
                        ),
                    )
                },
            );
            Some(notice.into_any_element())
        });
        let trouble = self
            .trouble
            .clone()
            .map(|words| Notice::new(Tone::Critical, "That did not work").text(words).into_any_element());
        let _ = cx;
        needs.chain(trouble).collect()
    }

    fn list(&self, mailboxes: &[Mailbox], is_alone: bool, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let words = self.words(cx);
        let place = self.place(cx);
        let title: SharedString = match self.here {
            _ if !words.is_empty() => "Search".into(),
            Here::Drafts => "Drafts".into(),
            Here::In(Place::Folder(id)) => {
                let all = mailboxes.iter().flat_map(|mailbox| &mailbox.folders);
                all.into_iter()
                    .find(|folder| folder.id == id)
                    .map_or("Folder".into(), |folder| folder.name.clone().into())
            }
            Here::In(place) => words::place(place).0.into(),
        };
        let filter = Button::icon_only(
            "only-unread",
            Icon::Named("filter"),
            if self.only_unread { "Show all of them" } else { "Only what is new" },
        )
        .kind(if self.only_unread { Look::Primary } else { Look::Subtle })
        .on_click(cx.listener(|this, _, _, cx| {
            this.only_unread = !this.only_unread;
            this.list = Loaded::Loading;
            this.load(cx);
            cx.notify();
        }));
        let filter = (self.here != Here::Drafts && words.is_empty()).then_some(filter);
        let head = match is_alone {
            true => Toolbar::new(title).inner().bare().right(div().children(filter)).into_any_element(),
            false => div()
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .h(style.metrics.title_bar_height)
                .pl(px(16.))
                .pr(px(10.))
                .child(drag_area())
                .child(div().relative().flex_1().min_w_0().truncate().text_subtitle(&style).child(title))
                .child(div().relative().occlude().children(filter))
                .into_any_element(),
        };
        let kinds = match place {
            Place::Inbox(kind) => Some(self.kinds(kind, cx)),
            _ => None,
        };
        let needs = self.needs(mailboxes, cx);
        let content = if self.here == Here::Drafts && words.is_empty() {
            self.drafts(cx)
        } else {
            match self.list.ready().map(Vec::len) {
                Some(0) if self.only_unread => nothing(("Nothing new", "You have seen all of it."), cx),
                Some(0) => nothing(words::nothing(place), cx),
                Some(count) => self.lines(count, cx),
                None => self.list.show(cx, |_| div().into_any_element()),
            }
        };
        let content = div()
            .size_full()
            .flex()
            .flex_col()
            .child(head)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(px(10.))
                    .px(px(12.))
                    .pb(px(8.))
                    .child(Field::new(&self.search, "Search all your mail").bare().icon(Icon::Search))
                    .children(kinds)
                    .child(smooth("mail-needs").in_gap(px(10.)).children(needs)),
            )
            .child(div().flex_1().min_h_0().child(content).rise(("list", self.turn), 0));
        div()
            .size_full()
            .key_context(KEYS)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Next, window, cx| this.step(1, window, cx)))
            .on_action(cx.listener(|this, _: &Before, window, cx| this.step(-1, window, cx)))
            .on_action(cx.listener(|this, _: &Archive, window, cx| {
                this.change(this.meant(cx), Change::Move(FolderRole::Archive), window, cx);
            }))
            .on_action(cx.listener(|this, _: &Trash, window, cx| {
                this.change(this.meant(cx), Change::Move(FolderRole::Trash), window, cx);
            }))
            .on_action(
                cx.listener(|this, _: &Flag, window, cx| this.toggle(|line| line.flagged, Change::Flag, window, cx)),
            )
            .on_action(cx.listener(|this, _: &Unread, window, cx| {
                this.toggle(|line| !line.unread, Change::Read, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Answer, window, cx| {
                this.with_open(cx, |open, cx| open.begin_answer(false, window, cx));
            }))
            .on_action(cx.listener(|this, _: &AnswerAll, window, cx| {
                this.with_open(cx, |open, cx| open.begin_answer(true, window, cx));
            }))
            .on_action(cx.listener(|this, _: &PassOn, window, cx| {
                this.with_open(cx, |open, cx| open.pass_on(window, cx));
            }))
            .on_action(cx.listener(|this, _: &Write, window, cx| this.write_new(window, cx)))
            .on_action(cx.listener(|this, _: &Seek, window, cx| {
                this.search.update(cx, |search, cx| search.focus(window, cx));
            }))
            .on_action(cx.listener(|this, _: &LetGo, _, cx| this.close(cx)))
            .child(content)
            .into_any_element()
    }

    fn with_open(&self, cx: &mut Context<Self>, act: impl FnOnce(&mut Reading, &mut Context<Reading>)) {
        if let Some(open) = &self.open {
            open.update(cx, act);
        }
    }

    /// The parts of the inbox, with how much is new in each.
    fn kinds(&self, here: Option<Kind>, cx: &mut Context<Self>) -> AnyElement {
        let counts = self.post.read(cx).counts;
        let count = |kind| match kind {
            Kind::ForYou => counts.for_you,
            Kind::Updates => counts.updates,
            Kind::News => counts.news,
        };
        let names = words::KINDS.map(|kind| match count(kind) {
            0 => SharedString::from(words::kind(kind)),
            count => format!("{}  {count}", words::kind(kind)).into(),
        });
        let at = words::KINDS.iter().position(|kind| Some(*kind) == here).unwrap_or(0);
        let this = cx.weak_entity();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                let mailbox = this.mailbox;
                this.go_to(Here::In(Place::Inbox(Some(words::KINDS[index]))), mailbox, window, cx);
            });
        };
        div().flex().child(Segmented::of("kinds", names.into(), at, pick)).into_any_element()
    }

    fn lines(&self, count: usize, cx: &mut Context<Self>) -> AnyElement {
        let is_more = usize::from(self.has_more);
        let rows = cx.processor(move |this: &mut Self, range: Range<usize>, _: &mut Window, cx: &mut Context<Self>| {
            let mine = this.post.read(cx).addresses();
            let now = ZonedDateTime::now();
            let open = this.open.as_ref().filter(|_| this.writing.is_none()).map(|open| open.read(cx).id);
            let says_to_answer = this.here != Here::In(Place::ToAnswer);
            let known = this.list.ready().map_or(0, Vec::len);
            if range.end + 12 > known {
                this.load_more(cx);
            }
            let rows = range.map(|at| {
                let Some(line) = this.list.ready().and_then(|lines| lines.get(at)) else {
                    let more = div().h(px(lines::HEIGHT)).flex().items_center().justify_center();
                    return more.child(progress_ring("more-mail", px(20.), cx)).into_any_element();
                };
                let is_chosen = this.chosen.contains(&line.id);
                let is_open = this.chosen.is_empty() && open == Some(line.id);
                let look = lines::Look { mine: &mine, is_open, is_chosen, says_to_answer };
                this.row(line, &look, &now, cx)
            });
            rows.collect::<Vec<_>>()
        });
        uniform_list("conversations", count + is_more, rows)
            .track_scroll(&self.scroll)
            .size_full()
            .px(px(6.))
            .into_any_element()
    }

    fn row(&self, line: &ThreadLine, look: &lines::Look, now: &ZonedDateTime, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let id = line.id;
        let tool = |name: &'static str, icon: Icon, hint: &'static str, change: Change, cx: &mut Context<Self>| {
            Button::icon_only((name, id.as_u64_pair().1), icon, hint).on_click(cx.listener(
                move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.change(vec![id], change, window, cx);
                },
            ))
        };
        let is_there = |role| {
            let here = (self.here, role);
            matches!(
                here,
                (Here::In(Place::Archive), FolderRole::Archive) | (Here::In(Place::Trash), FolderRole::Trash)
            )
        };
        let archive = match is_there(FolderRole::Archive) || is_there(FolderRole::Trash) {
            true => tool("inbox", ENVELOPE, "Back to the inbox", Change::Move(FolderRole::Inbox), cx),
            false => tool("archive", Icon::Archive, "Archive", Change::Move(FolderRole::Archive), cx),
        };
        let trash = (!is_there(FolderRole::Trash))
            .then(|| tool("trash", Icon::Delete, "To the trash", Change::Move(FolderRole::Trash), cx));
        let read = match line.unread {
            true => tool("read", Icon::Check, "Mark as read", Change::Read(true), cx),
            false => tool("unread", Icon::Named("bell"), "Mark as new", Change::Read(false), cx),
        };
        let tools = div()
            .flex()
            .rounded(style.metrics.control_radius)
            .bg(c.flyout)
            .border_1()
            .border_color(c.flyout_border)
            .shadow_xs()
            .child(read)
            .child(archive)
            .children(trash);
        lines::draw(line, look, now, tools, cx)
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| this.click(id, event, window, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if !this.chosen.contains(&id) {
                        this.chosen.clear();
                    }
                    let about = if this.chosen.is_empty() { vec![id] } else { this.meant(cx) };
                    let (options, deeds) = this.deeds(&about, cx);
                    let this = cx.weak_entity();
                    let pick = move |index: usize, window: &mut Window, cx: &mut App| {
                        let _ = this.update(cx, |this, cx| this.change(about.clone(), deeds[index], window, cx));
                    };
                    open_menu(event.position, options, pick, window, cx);
                }),
            )
            .into_any_element()
    }

    /// Everything that can be done with these, for a menu.
    fn deeds(&self, threads: &[Uuid], cx: &App) -> (Vec<Picked>, Vec<Change>) {
        let known: Vec<&ThreadLine> = threads.iter().filter_map(|id| self.line(*id)).collect();
        let open = self.open.as_ref().and_then(|open| open.read(cx).thread.ready()).map(|thread| &thread.line);
        let known = if known.is_empty() { open.into_iter().collect() } else { known };
        let all = |is_so: fn(&ThreadLine) -> bool| known.iter().all(|line| is_so(line));
        let place = self.place(cx);
        let mut deeds = Vec::new();
        let mut add = |picked: Picked, change: Change| deeds.push((picked, change));
        let (is_new, is_flagged, waits) =
            (all(|line| line.unread), all(|line| line.flagged), all(|line| line.to_answer));
        let words = if is_new { "Mark as read" } else { "Mark as new" };
        add(Picked::from(words).icon(if is_new { Icon::Check } else { Icon::Bell }).keys("U"), Change::Read(is_new));
        let words = if is_flagged { "Take the flag away" } else { "Flag" };
        add(Picked::from(words).icon(Icon::Named("flag")).keys("S"), Change::Flag(!is_flagged));
        let words = if waits { "Needs no answer" } else { "Needs an answer" };
        add(Picked::from(words).icon(Icon::Reply), Change::ToAnswer(!waits));
        let moves = [
            (FolderRole::Inbox, "Back to the inbox", ENVELOPE, None),
            (FolderRole::Archive, "Archive", Icon::Archive, Some("E")),
            (FolderRole::Trash, "To the trash", Icon::Delete, Some("Del")),
            (FolderRole::Spam, "This is spam", Icon::Named("not-allowed"), None),
        ];
        let mut is_first = true;
        for (role, words, icon, keys) in moves {
            // Only where that changes something. In the inbox and its like, nothing has to go back.
            let is_there = !words::leaves(place, Change::Move(role));
            let is_odd = role == FolderRole::Inbox && !matches!(place, Place::Archive | Place::Spam | Place::Trash);
            if is_odd || (is_there && matches!(place, Place::Archive | Place::Spam | Place::Trash)) {
                continue;
            }
            let mut picked = Picked::from(words).icon(icon);
            if let Some(keys) = keys {
                picked = picked.keys(keys);
            }
            add(if std::mem::take(&mut is_first) { picked.divided() } else { picked }, Change::Move(role));
        }
        if let Place::Inbox(_) = place {
            let others = words::KINDS.into_iter().filter(|kind| !known.iter().all(|line| line.kind == *kind));
            for (index, kind) in others.enumerate() {
                let picked = Picked::from(words::kind(kind));
                let picked = if index == 0 { picked.heading("Mail from there belongs to").divided() } else { picked };
                add(picked, Change::Sort(kind));
            }
        }
        // Folders are in one mailbox.
        let first = known.first().map(|line| line.mailbox);
        let is_one = known.iter().all(|line| Some(line.mailbox) == first);
        let mailbox = first.filter(|_| is_one).and_then(|id| self.post.read(cx).mailbox(id));
        let folders = mailbox.into_iter().flat_map(|mailbox| &mailbox.folders);
        let folders = folders.filter(|folder| folder.role.is_none() && place != Place::Folder(folder.id));
        for (index, folder) in folders.take(12).enumerate() {
            let picked = Picked::from(folder.name.clone()).icon(Icon::Folder);
            let picked = if index == 0 { picked.heading("Move to").divided() } else { picked };
            add(picked, Change::MoveTo(folder.id));
        }
        deeds.into_iter().unzip()
    }

    fn drafts(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let drafts: Vec<Draft> = self.post.read(cx).open_drafts().cloned().collect();
        if drafts.is_empty() {
            return nothing(("No drafts", "What you begin to write waits here until you send it."), cx);
        }
        let now = ZonedDateTime::now();
        let open = self.writing.as_ref().map(|writing| writing.read(cx).draft.id);
        let rows = drafts.into_iter().enumerate().map(|(turn, draft)| {
            let to = match draft.content.to.is_empty() {
                true => "To nobody yet".to_owned(),
                false => format!("To {}", words::people(&draft.content.to, &[])),
            };
            let failed = matches!(draft.state, DraftState::Failed { .. });
            let beginning: String = draft.content.text.split_whitespace().take(24).collect::<Vec<_>>().join(" ");
            let subject = words::subject(&draft.content.subject);
            let row = div()
                .id(draft.id)
                .flex()
                .flex_col()
                .flex_none()
                .px(px(14.))
                .py(px(10.))
                .cursor_pointer()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().min_w_0().truncate().text_body(&style).child(to))
                        .when(draft.by_ai, |this| this.child(Icon::Sparkle.size(px(14.))))
                        .child(
                            div()
                                .flex_none()
                                .text_caption(&style)
                                .child(hub_chat_ui::days::short_time(draft.changed_at, &now)),
                        ),
                )
                .child(div().truncate().text_body(&style).child(subject))
                .child(match failed {
                    true => div().truncate().text_body(&style).text_color(c.critical).child("It could not be sent"),
                    false => div().truncate().text_body(&style).text_color(c.text_secondary).child(beginning),
                });
            let is_open = open == Some(draft.id);
            to_go_to(row, is_open, cx)
                .on_click(cx.listener(move |this, _, window, cx| this.write(draft.clone(), false, window, cx)))
                .rise(("draft", turn), turn)
                .into_any_element()
        });
        let rows: Vec<_> = rows.collect();
        div()
            .id("drafts")
            .size_full()
            .overflow_y_scroll()
            .px(px(6.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .children(rows)
            .into_any_element()
    }

    /// The tools of what is open.
    fn toolbar(&self, is_alone: bool, cx: &mut Context<Self>) -> Toolbar {
        let back = || {
            Button::icon_only("back-to-list", Icon::Back, "Back to the list")
                .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
        };
        let toolbar = match &self.writing {
            Some(_) => Toolbar::new("New mail").inner().bare(),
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
                tool("to-inbox", ENVELOPE, "Back to the inbox", Change::Move(FolderRole::Inbox), cx)
            }
            _ => tool("to-archive", Icon::Archive, "Archive (E)", Change::Move(FolderRole::Archive), cx),
        };
        let trash = (place != Place::Trash)
            .then(|| tool("to-trash", Icon::Delete, "To the trash (Del)", Change::Move(FolderRole::Trash), cx));
        let flag = match is_flagged {
            true => tool("no-flag", Icon::Named("flag"), "Take the flag away (S)", Change::Flag(false), cx),
            false => tool("flag", Icon::Named("flag-it"), "Flag (S)", Change::Flag(true), cx),
        };
        let (options, deeds) = self.deeds(&meant, cx);
        let this = cx.weak_entity();
        let trigger = Button::icon_only("mail-deeds", Icon::More, "More");
        let more = menu("mail-deeds-menu", trigger, Anchor::TopRight, options, move |index, window, cx| {
            let _ = this.update(cx, |this, cx| this.change(this.meant(cx), deeds[index], window, cx));
        });
        toolbar.right(archive).right(div().children(trash)).right(flag).right(more)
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
                    div()
                        .text_body(&style)
                        .text_color(c.text_secondary)
                        .child("The buttons above are for all of them."),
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
            (0, 0) => "All done".to_owned(),
            (0, _) => "Nothing new".into(),
            (1, _) => "1 new mail for you".into(),
            (count, _) => format!("{count} new mails for you"),
        };
        let note = match counts.to_answer {
            0 => "Nobody waits for an answer.".to_owned(),
            1 => "Somebody waits for your answer.".into(),
            count => format!("{count} people wait for your answer."),
        };
        let answer = (counts.to_answer > 0 && self.here != Here::In(Place::ToAnswer)).then(|| {
            let mailbox = self.mailbox;
            Button::new("see-to-answer", "Show me").icon(Icon::Reply).on_click(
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
            .child(Light::new("mail-light", px(54.)))
            .child(div().pt(px(12.)).text_title(&style).child(title))
            .child(div().text_body(&style).text_color(c.text_secondary).child(note))
            .children(answer.map(|answer| div().pt(px(6.)).child(answer)))
            .rise("quiet", 0)
            .into_any_element()
    }

    /// There is no mailbox yet.
    fn welcome(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let welcome = self.welcome.get_or_insert_with(|| cx.new(Welcome::new));
        div().size_full().child(welcome.clone()).into_any_element()
    }
}

/// What this is good for, with the services somebody may have.
struct Welcome {
    services: Loaded<Vec<Service>>,
}

impl Welcome {
    fn new(cx: &mut Context<Self>) -> Self {
        let session = Account::session(cx);
        Loaded::fetch(cx, |this: &mut Self| &mut this.services, async move { session.mail_services().await });
        Self { services: Loaded::Loading }
    }
}

impl Render for Welcome {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let services = self.services.ready().cloned().unwrap_or_default();
        let pick = |service: &Service, window: &mut Window, cx: &mut App| Connect::ask_for(service.clone(), window, cx);
        div().size_full().flex().items_center().justify_center().p(px(28.)).child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(14.))
                .max_w(px(500.))
                .text_center()
                .child(ENVELOPE.size(px(76.)))
                .child(div().text_title(&style).child("Your mail, sorted before you look"))
                .child(div().text_body(&style).text_color(c.text_secondary).child(
                    "Add the mailbox you have. Your assistant puts newsletters aside, says in a line what a mail is \
                         about, and writes answers with you.",
                ))
                .child(div().pt(px(10.)).w(px(470.)).child(service_tiles(&services, pick, cx)))
                .child(
                    div().pt(px(6.)).child(
                        Button::new("add", "Add your mail")
                            .primary()
                            .large()
                            .on_click(|_, window, cx| Connect::ask(window, cx)),
                    ),
                )
                .child(
                    div().flex().items_center().gap(px(8.)).child(Icon::Lock.size(px(14.))).child(
                        div()
                            .text_caption(&style)
                            .child("Nobody else at home can see it, not even by asking the assistant."),
                    ),
                )
                .rise("welcome", 0),
        )
    }
}

fn nothing((title, note): (&'static str, &'static str), cx: &App) -> AnyElement {
    let style = cx.style();
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .px(px(24.))
        .pb(px(60.))
        .gap(px(4.))
        .text_center()
        .child(div().text_strong(&style).child(title))
        .child(div().text_body(&style).text_color(style.colors.text_secondary).child(note))
        .into_any_element()
}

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

async fn tell(session: Session, changes: Vec<(Vec<Uuid>, Change)>) -> Result<(), Error> {
    for (threads, change) in changes {
        if !threads.is_empty() {
            session.change_mail(threads, change).await?;
        }
    }
    Ok(())
}

/// Where conversations are now, as what brings them back there.
async fn folders_of(session: Session, threads: Vec<Uuid>, place: Place) -> Result<Vec<(Vec<Uuid>, Change)>, Error> {
    let role = match place {
        Place::Inbox(_) => FolderRole::Inbox,
        Place::Archive => FolderRole::Archive,
        Place::Spam => FolderRole::Spam,
        Place::Trash => FolderRole::Trash,
        Place::Folder(folder) => return Ok(vec![(threads, Change::MoveTo(folder))]),
        // These show conversations from many folders.
        Place::ToAnswer | Place::Flagged | Place::Sent | Place::Everywhere => {
            let mailboxes = session.mailboxes().await?;
            let folders: Vec<&Folder> = mailboxes.iter().flat_map(|mailbox| &mailbox.folders).collect();
            let mut back = Vec::new();
            for id in threads {
                let thread = session.mail_thread(id).await?;
                let there = folders.iter().filter(|folder| thread.folders.contains(&folder.id));
                // What somebody sent stays where it is, whatever happens to the rest.
                let mut there =
                    there.filter(|folder| !matches!(folder.role, Some(FolderRole::Sent | FolderRole::Drafts)));
                back.extend(there.next().map(|folder| match folder.role {
                    Some(role) => (vec![id], Change::Move(role)),
                    None => (vec![id], Change::MoveTo(folder.id)),
                }));
            }
            return Ok(back);
        }
    };
    Ok(vec![(threads, Change::Move(role))])
}

fn bind_keys(cx: &mut App) {
    struct Bound;
    impl Global for Bound {}
    if cx.has_global::<Bound>() {
        return;
    }
    cx.set_global(Bound);
    let here = Some(KEYS);
    // The letters are those that people know from Gmail.
    cx.bind_keys([
        KeyBinding::new("down", Next, here),
        KeyBinding::new("j", Next, here),
        KeyBinding::new("up", Before, here),
        KeyBinding::new("k", Before, here),
        KeyBinding::new("e", Archive, here),
        KeyBinding::new("delete", Trash, here),
        KeyBinding::new("backspace", Trash, here),
        KeyBinding::new("r", Answer, here),
        KeyBinding::new("a", AnswerAll, here),
        KeyBinding::new("f", PassOn, here),
        KeyBinding::new("s", Flag, here),
        KeyBinding::new("u", Unread, here),
        KeyBinding::new("/", Seek, here),
        KeyBinding::new("c", Write, here),
        KeyBinding::new("escape", LetGo, here),
    ]);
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
        let shows_one = self.open.is_some() || self.writing.is_some() || self.chosen.len() > 1;
        let places = self.places(&mailboxes, window, cx);
        let page = match is_wide {
            true => {
                let list = self.list(&mailboxes, false, cx);
                let list = side("mail-list", Edge::Left, LIST, list, cx).into_any_element();
                let pane = div().flex_1().min_w_0().h_full().child(self.pane(false, cx));
                div().size_full().flex().child(list).child(pane).into_any_element()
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
