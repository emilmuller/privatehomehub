//! The whole page: the places on the left, the conversations in one of them, and the one that is open.

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    time::Duration,
};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, ClickEvent, Context, Div, ElementId, Entity, MouseButton, MouseDownEvent, Pixels, Point,
    ScrollStrategy, SharedString, Stateful, Subscription, Task, UniformListScrollHandle, Window, canvas, div, point,
    px, size, uniform_list,
};
use hub_accounts_ui::{service_tile, service_tiles};
use hub_app::{
    Account, HomeAssistant, Loaded, can_undo, failure, gone, keep_in, on_change, online, online_aside, tint::Tint,
    words::many,
};
use hub_client::{
    Error, Session,
    protocol::{
        accounts::Service,
        contacts::{CONTACTS, KNOWN},
        mail::{
            Change, Draft, DraftState, FindThreads, Folder, FolderRole, Kind, Label, Last, Mailbox, MailboxState,
            NewDraft, NewRule, Party, Place, RuleDetails, SendDraft, ThreadLine,
        },
    },
};
use hub_ui::{
    ActiveStyle, AfterClick, Button, Edge, Field, Icon, ListKey, ListKeys, Notice, Order, PATIENCE, Picked,
    RightClickMenu, Rows, Scrolls, Segmented, Side, StyledText, Tone, Toolbar, Tools, Turn, apart, high, list_title,
    main_row, menu, motion::Appears, on_page, open_menu, page_bounds, page_width, progress_ring, screen, share_ring,
    side, side_heading, side_icon, side_item, side_item_with, side_title, smooth, wide, with_bar, with_list,
};
use jiff::{Timestamp, ZonedDateTime};
use uuid::Uuid;

use crate::{
    ENVELOPE, ENVELOPE_OPEN, Email, INBOX, MAIL, activity,
    assistant::Assistant,
    composer::{Composer, Done},
    designed,
    filter::Filter,
    keys::{self, *},
    lines::{self, DraggedMail},
    mailbox::{add_mailbox, add_mailbox_at, look_at_mailbox},
    overview::{Go, Overview},
    post::{Post, is_looked_at},
    reading::{Reading, Wants, make_room},
    rules::RuleForm,
    settings::{Settings, Topic, Went},
    who::Act,
    words,
};

const PLACES: f32 = 224.;
const LIST: f32 = 372.;
/// With less room, there is either the list or a conversation.
const THREE: f32 = 1020.;
/// Whoever only passes by did not read it.
const SEEN_AFTER: Duration = Duration::from_millis(700);
/// How long the pointer stays on what somebody may want to open, and does not only pass over.
const POINTED: Duration = Duration::from_millis(40);
/// How long to wait with the next one, so that the one that somebody has just opened comes first.
const STEPPED: Duration = Duration::from_millis(120);
/// The same for the one that somebody sees once they archive or delete what they opened. They look at that first.
const OPENED: Duration = Duration::from_millis(300);
/// So many are ready to be opened at the most.
const MOST_AHEAD: usize = 4;
/// What deletes permanently looks different from the trash.
const ERASE: Icon = Icon::Named("delete-forever");
/// How long to wait before asking for more once that did not work.
const ASKS_AGAIN: Duration = Duration::from_secs(5);
/// How often the list of drafts is new while somebody looks at it.
const DRAFTS_AGAIN: Duration = Duration::from_secs(12);

/// What is beside the places.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Here {
    /// What the assistant does with the mail.
    Assistant,
    In(Place),
    Drafts,
    /// What goes out later.
    Scheduled,
    Settings(Topic),
}

/// What is beside the list.
#[derive(Clone, PartialEq)]
enum Beside {
    Writing(Entity<Composer>),
    /// How many are chosen.
    Several(SharedString),
    Open(Entity<Reading>),
    /// Something that goes out later.
    Waiting(Box<Draft>),
    Overview,
}

/// Drafts that somebody sent or deleted here, and whether the list of the hub says so too. One that was asked for right
/// before still has them as they were, and that does not mean that somebody wants them back.
type Handed = BTreeMap<Uuid, bool>;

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
    /// The list is still the one from before, because the next one is on its way.
    is_old: bool,
    /// The next one is of another place. Nothing in it glides from where it was in this one.
    goes_away: bool,
    /// Where everything in the list is, so that it glides when something comes or goes.
    order: Order<Uuid>,
    _patience: Option<Task<()>>,
    open: Option<Entity<Reading>>,
    _open: Option<Subscription>,
    /// Those that somebody may open next, so that they are there at once. The last is the likeliest.
    ahead: Vec<Entity<Reading>>,
    /// The one that is about to be among them.
    nearing: Option<(Uuid, Task<()>)>,
    /// The same for the one that follows the open one.
    follows: Option<Task<()>>,
    seen: Option<Task<()>>,
    /// Somebody has marked the open conversation as unread, so it stays like that until they open it again.
    stays_unread: bool,
    /// Several at once.
    chosen: BTreeSet<Uuid>,
    /// Where somebody began to pick several.
    anchor: Option<Uuid>,
    /// A mail that begins a conversation.
    writing: Option<Entity<Composer>>,
    _writing: Option<Subscription>,
    /// The email that waits for its time and that somebody looks at.
    waiting: Option<Uuid>,
    /// Those that leave in a moment. If one is stopped, it opens again.
    leaving: Handed,
    /// Those that somebody deleted while they wrote them. If one comes back, it opens again, too.
    dropped: Handed,
    search: Entity<InputState>,
    searches: Option<Task<()>>,
    scroll: UniformListScrollHandle,
    /// The keys of the conversations.
    keys: ListKeys,
    /// The keys of the places on the left.
    places: ListKeys,
    trouble: Option<SharedString>,
    welcome: Option<Entity<Welcome>>,
    settings: Option<Entity<Settings>>,
    /// What stands where a conversation would be, as long as none is open.
    overview: Entity<Overview>,
    assistant: Entity<Assistant>,
}

impl MailPage {
    /// The page in this window.
    pub fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, Self::new)
    }

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        keys::bind(cx);
        designed::get_ready();
        Self::follow_drafts(cx);
        let post = Post::of(cx);
        cx.observe_in(&post, window, |this, _, window, cx| {
            this.hear_of_drafts(window, cx);
            cx.notify();
        })
        .detach();
        on_change(cx, &[hub_client::protocol::mail::MAIL, CONTACTS, KNOWN], |this, cx| this.load(cx));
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
        let overview = cx.new(|cx| Overview::new(window, cx));
        cx.subscribe_in(&overview, window, |this, _, go: &Go, window, cx| this.follow(go, window, cx)).detach();
        let assistant = cx.new(|cx| Assistant::new(overview.clone(), cx));
        cx.observe(&assistant, |_, _, cx| cx.notify()).detach();
        let scroll = UniformListScrollHandle::new();
        let keys = ListKeys::long(&scroll, cx);
        keys.focus(window, cx);
        let mut this = Self {
            post,
            here: Here::In(Place::Inbox(Some(Kind::ForYou))),
            mailbox: None,
            list: Loaded::Loading,
            has_more: false,
            is_loading_more: false,
            filters: BTreeSet::new(),
            asked: 0,
            is_old: false,
            goes_away: false,
            order: Order::default(),
            _patience: None,
            open: None,
            _open: None,
            ahead: Vec::new(),
            nearing: None,
            follows: None,
            seen: None,
            stays_unread: false,
            chosen: BTreeSet::new(),
            anchor: None,
            writing: None,
            _writing: None,
            waiting: None,
            leaving: Handed::new(),
            dropped: Handed::new(),
            search,
            searches: None,
            scroll,
            keys,
            places: ListKeys::new(cx),
            trouble: None,
            welcome: None,
            settings: None,
            overview,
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
            words: words.collect::<Vec<_>>().join(" ").trim().to_owned(),
            ..FindThreads::default()
        }
    }

    /// Asks for the list again, as long as somebody has it by now.
    fn load(&mut self, cx: &mut Context<Self>) {
        self.asked += 1;
        let (asked, find, session) = (self.asked, self.find(cx), Account::session(cx));
        let shown = self.list.ready().filter(|_| !self.is_old).map(Vec::len);
        let call = load(session, find, shown.unwrap_or(0));
        let answer = if shown.is_some() { online_aside(cx, call) } else { online(cx, call) };
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                if this.asked != asked {
                    return;
                }
                this.is_loading_more = false;
                match answer {
                    Ok((lines, has_more)) => {
                        if !this.lists_drafts(cx) {
                            this.chosen.retain(|id| lines.iter().any(|line| line.id == *id));
                        }
                        this.has_more = has_more;
                        this.list = Loaded::Ready(lines);
                        if std::mem::take(&mut this.goes_away) {
                            this.order = Order::default();
                        }
                        this.is_old = false;
                    }
                    Err(error) if this.is_old || this.list.ready().is_none() => {
                        this.list = Loaded::Failed(failure(&error, cx));
                        this.is_old = false;
                    }
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load_more(&mut self, cx: &mut Context<Self>) {
        let Some(last) = self.list.ready().and_then(|lines| lines.last()) else { return };
        if self.is_loading_more || !self.has_more || self.is_old {
            return;
        }
        self.is_loading_more = true;
        let asked = self.asked;
        let find = FindThreads { after: Some(Last { at: last.at, id: last.id }), ..self.find(cx) };
        let session = Account::session(cx);
        let answer = online(cx, async move { session.mail_threads(&find).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            if answer.is_err() {
                // The list asks again as soon as it may, also while the hub can't be reached.
                cx.background_executor().timer(ASKS_AGAIN).await;
            }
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
        self.wait_for_list(cx);
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.load(cx);
        cx.notify();
    }

    /// Another list comes, and takes the place of this one. If that takes longer than anybody wants to wait, the page
    /// says so.
    fn wait_for_list(&mut self, cx: &mut Context<Self>) {
        self.is_old = true;
        self._patience = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PATIENCE).await;
            let _ = this.update(cx, |this, cx| {
                if this.is_old {
                    this.list = Loaded::Loading;
                    cx.notify();
                }
            });
        }));
    }

    /// Shows the conversations of a place, and the keys go to them.
    pub fn go_to(&mut self, here: Here, mailbox: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        self.look_at(here, mailbox, window, cx);
        self.keys.focus(window, cx);
    }

    fn look_at(&mut self, here: Here, mailbox: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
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
        if here == Here::Drafts {
            self.post.update(cx, |post, cx| post.load_drafts(cx));
        }
        self.here = here;
        self.mailbox = mailbox;
        self.filters.clear();
        self.wait_for_list(cx);
        self.goes_away = true;
        self.order = Order::default();
        self.has_more = false;
        self.trouble = None;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.close(cx);
        self.load(cx);
        cx.notify();
    }

    /// The hub only looks for drafts from other programs every few minutes, unless somebody waits for them.
    fn follow_drafts(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(DRAFTS_AGAIN).await;
                let asked = this.update(cx, |this, cx| {
                    if this.here == Here::Drafts && is_looked_at(cx) {
                        this.post.update(cx, |post, cx| post.load_drafts(cx));
                    }
                });
                if asked.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// To where somebody goes from the overview.
    fn follow(&mut self, go: &Go, window: &mut Window, cx: &mut Context<Self>) {
        let inbox = |kind| Here::In(Place::Inbox(Some(kind)));
        let (thread, idea) = match go {
            Go::Change(thread, change) => return self.change(vec![*thread], *change, window, cx),
            Go::Newsletters => return self.go_to(inbox(Kind::News), None, window, cx),
            Go::Activity => return self.show_activity(None, window, cx),
            Go::Open(thread) => (*thread, None),
            Go::Take(thread, idea) => (*thread, Some(idea.clone())),
        };
        if self.here == Here::Assistant {
            self.go_to(inbox(Kind::ForYou), None, window, cx);
        }
        self.show(thread, window, cx);
        if let (Some(idea), Some(open)) = (idea, &self.open) {
            open.update(cx, |open, cx| open.take(idea, window, cx));
        }
    }

    /// What happened to a conversation, or to all mail, in a window of its own.
    fn show_activity(&mut self, thread: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        let (this, page) = (cx.weak_entity(), window.window_handle());
        let go = move |go: activity::Go, cx: &mut App| {
            let _ = page.update(cx, |_, window, cx| {
                window.activate_window();
                this.update(cx, |this, cx| match go {
                    activity::Go::Open(thread) => this.follow(&Go::Open(thread), window, cx),
                    activity::Go::Rules => this.go_to(Here::Settings(Topic::Rules), this.mailbox, window, cx),
                })
            });
        };
        activity::open(thread, go, window, cx);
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
            open.update(cx, |open, cx| open.go(cx));
        }
        if let Some(writing) = self.writing.take() {
            writing.update(cx, Composer::leave);
        }
        self.waiting = None;
        self.seen = None;
        self.stays_unread = false;
        self.follows = None;
    }

    fn show(&mut self, thread: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.anchor = Some(thread);
        self.chosen.clear();
        if self.writing.is_none() && self.open.as_ref().is_some_and(|open| open.read(cx).id == thread) {
            return cx.notify();
        }
        self.leave(cx);
        let open = match self.ahead.iter().position(|one| one.read(cx).id == thread) {
            Some(at) => self.ahead.remove(at),
            None => self.make(thread, cx),
        };
        self._open = Some(cx.subscribe_in(&open, window, |this, open, wants: &Wants, window, cx| match wants {
            Wants::Change(change) => {
                let id = open.read(cx).id;
                this.change(vec![id], *change, window, cx);
            }
            Wants::Seen => this.see(open.read(cx).id, cx),
            Wants::Unread(mail) => {
                this.keep_unread(cx);
                this.apply(&[open.read(cx).id], Change::Read(false), cx);
                this.tell(vec![(vec![*mail], Change::Read(false))], cx);
            }
            Wants::Sent(draft) => drop(this.leaving.insert(*draft, false)),
            Wants::Edit(draft) => this.stop_and_open(*draft, window, cx),
            Wants::SendNow(draft) => this.send_scheduled(*draft, None, cx),
            Wants::Dropped(draft) => drop(this.dropped.insert(*draft, false)),
            Wants::About(act) => this.about(vec![open.read(cx).id], act, window, cx),
            Wants::Activity => this.show_activity(Some(open.read(cx).id), window, cx),
        }));
        open.update(cx, |open, cx| open.come(window, cx));
        self.open = Some(open);
        self.follows = next_of(&self.listed(cx), &[thread]).map(|next| self.get_ready(next, OPENED, cx));
        cx.notify();
    }

    fn make(&self, thread: Uuid, cx: &mut Context<Self>) -> Entity<Reading> {
        let known = self.list.ready().and_then(|lines| lines.iter().find(|line| line.id == thread));
        let subject = known.map(|line| words::subject(&line.subject));
        cx.new(|cx| Reading::new(thread, subject, cx))
    }

    /// Gets a conversation ready that somebody may open next, unless they think of something else before.
    fn near(&mut self, thread: Uuid, after: Duration, cx: &mut Context<Self>) {
        if self.lists_drafts(cx) || self.opened(cx) == Some(thread) {
            return;
        }
        self.nearing = Some((thread, self.get_ready(thread, after, cx)));
    }

    fn get_ready(&self, thread: Uuid, after: Duration, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(after).await;
            let _ = this.update(cx, |this, cx| {
                // They may have opened it meanwhile.
                if this.opened(cx) == Some(thread) {
                    return;
                }
                let known = this.ahead.iter().position(|one| one.read(cx).id == thread);
                let next = match known {
                    Some(at) => this.ahead.remove(at),
                    None => this.make(thread, cx),
                };
                this.ahead.push(next);
                if this.ahead.len() > MOST_AHEAD {
                    this.ahead.remove(0);
                }
            });
        })
    }

    /// The pointer came to a conversation in the list, or left it.
    fn point_at(&mut self, thread: Uuid, is_there: bool, cx: &mut Context<Self>) {
        if is_there {
            self.near(thread, POINTED, cx);
        } else if self.nearing.as_ref().is_some_and(|(near, _)| *near == thread) {
            self.nearing = None;
        }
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
        self.keys.focus(window, cx);
    }

    /// Somebody reads it, so it is not new any more a moment later.
    fn see(&mut self, thread: Uuid, cx: &mut Context<Self>) {
        if self.stays_unread {
            return;
        }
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

    /// Somebody wants to come back to what is open, so looking at it does not count any more.
    fn keep_unread(&mut self, cx: &mut Context<Self>) {
        (self.seen, self.stays_unread) = (None, true);
        cx.notify();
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
        if let Some(id) = self.opened(cx) {
            self.choose(id, cx);
        }
    }

    /// Everything that is in the list so far, or nothing if that is how it is.
    fn choose_all(&mut self, cx: &mut Context<Self>) {
        let listed = self.listed(cx);
        self.chosen = if self.chosen.len() == listed.len() { BTreeSet::new() } else { listed.into_iter().collect() };
        cx.notify();
    }

    /// A click on a line of the list, whatever it has.
    fn click(&mut self, id: Uuid, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.keys.focus(window, cx);
        let keys = event.modifiers();
        if keys.secondary(cx) {
            if self.chosen.is_empty() {
                self.chosen.extend(self.opened(cx));
            }
            if !self.chosen.remove(&id) {
                self.chosen.insert(id);
            }
            self.anchor = Some(id);
        } else if keys.shift {
            let listed = self.listed(cx);
            let at = |id: Uuid| listed.iter().position(|one| *one == id);
            let (Some(to), from) = (at(id), self.anchor.and_then(at)) else { return };
            let from = from.unwrap_or(to);
            self.chosen = listed[from.min(to)..=from.max(to)].iter().copied().collect();
        } else {
            return self.show_line(id, window, cx);
        }
        cx.notify();
    }

    fn show_line(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if self.lists_drafts(cx) { self.show_draft(id, window, cx) } else { self.show(id, window, cx) }
    }

    /// How many are in the list, and which of them is open.
    fn rows(&self, cx: &App) -> Rows {
        let (listed, open) = (self.listed(cx), self.opened(cx));
        Rows::new(listed.len(), open.and_then(|open| listed.iter().position(|id| *id == open)))
    }

    fn step(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let listed = self.listed(cx);
        let Some(last) = listed.len().checked_sub(1) else { return };
        let here = self.opened(cx).and_then(|open| listed.iter().position(|id| *id == open));
        self.select(here.map_or(0, |here| here.saturating_add_signed(by).min(last)), window, cx);
    }

    fn select(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.opened(cx).and_then(|open| self.listed(cx).iter().position(|id| *id == open));
        let is_down = before.is_none_or(|before| before <= row);
        if let Some(id) = self.listed(cx).get(row) {
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            self.show_line(*id, window, cx);
        }
        // Whoever goes through the list with the keys mostly goes on to the next one.
        let next = if is_down { Some(row + 1) } else { row.checked_sub(1) };
        if let Some(id) = next.and_then(|next| self.listed(cx).get(next).copied()) {
            self.near(id, STEPPED, cx);
        }
    }

    /// The keys that are not among those of the page, see [`keys`].
    fn on_key(&mut self, key: ListKey, window: &mut Window, cx: &mut Context<Self>) {
        match key {
            ListKey::Select(row) => self.select(row, window, cx),
            ListKey::Fold(_) => self.places.focus(window, cx),
            _ => {}
        }
        cx.notify();
    }

    // Writing

    pub fn write_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.begin(Email::default(), window, cx);
    }

    /// Does what somebody chose on the card of a person. `threads` are the conversations it was about.
    fn about(&mut self, threads: Vec<Uuid>, act: &Act, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            Act::Write(who) => self.begin(Email { to: vec![who.clone()], ..Email::default() }, window, cx),
            Act::Find(words) => self.look_for(words.clone(), window, cx),
            Act::Rule(who) => RuleForm::begin(who, window, cx),
            Act::Block(who) => self.block(threads, who.clone(), window, cx),
        }
    }

    /// Begins an email with whatever is known of it already.
    pub fn begin(&mut self, email: Email, window: &mut Window, cx: &mut Context<Self>) {
        // There is nothing to send it from yet.
        if self.post.read(cx).mailboxes.ready().is_some_and(Vec::is_empty) {
            return add_mailbox(window, cx);
        }
        let new = NewDraft { mailbox: self.mailbox, begins: None };
        let (files, words) = (email.files.clone(), email);
        let session = Account::session(cx);
        let answer = online(cx, async move {
            let draft = session.begin_mail(&new).await?;
            if words.is_empty() {
                return Ok(draft);
            }
            let content = words.into_content(draft.content);
            session.change_mail_draft(draft.id, &content).await
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| match answer {
                Ok(draft) => {
                    this.write(draft, true, window, cx);
                    if let Some(writing) = this.writing.clone().filter(|_| !files.is_empty()) {
                        writing.update(cx, |writing, cx| writing.add_files(files, window, cx));
                    }
                    this.begin_typing(window, cx);
                }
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
                    let is_there = open.answer.as_ref().is_some_and(|answer| answer.read(cx).draft.id == draft.id);
                    if !is_there {
                        // Several can answer the same conversation.
                        open.leave(cx);
                        open.show_answer(draft, is_new, window, cx);
                    }
                });
            }
            return;
        }
        self.close(cx);
        let writing = cx.new(|cx| Composer::new(draft, is_new, window, cx));
        self._writing = Some(cx.subscribe(&writing, |this, _, done: &Done, cx| {
            match done {
                Done::Written => return,
                Done::Dropped(id) => this.dropped.insert(*id, false),
                Done::Sent(id) => this.leaving.insert(*id, false),
            };
            this.writing = None;
            cx.notify();
        }));
        self.writing = Some(writing);
        cx.notify();
    }

    /// Whoever stops a mail that was about to leave wants to change something in it, and whoever brings one back wants to go
    /// on with it.
    fn hear_of_drafts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let post = self.post.read(cx);
        if self.waiting.is_some_and(|id| !post.scheduled().iter().any(|(_, draft)| draft.id == id)) {
            self.waiting = None;
        }
        if self.lists_drafts(cx) {
            let listed = self.listed(cx);
            self.chosen.retain(|id| listed.contains(id));
        }
        if self.leaving.is_empty() && self.dropped.is_empty() {
            return;
        }
        let drafts = self.post.read(cx).drafts.clone();
        let find = |id: &Uuid| drafts.iter().find(|draft| draft.id == *id);
        let mut again = None;
        self.leaving.retain(|id, is_known| match find(id) {
            Some(draft) if matches!(draft.state, DraftState::Waiting { .. } | DraftState::Sending) => {
                *is_known = true;
                true
            }
            Some(draft) if *is_known && draft.state == DraftState::Writing => {
                again = Some(draft.clone());
                false
            }
            _ => !*is_known,
        });
        self.dropped.retain(|id, is_known| match find(id) {
            Some(draft) if *is_known => {
                again = Some(draft.clone());
                false
            }
            found => {
                *is_known |= found.is_none();
                true
            }
        });
        if let Some(draft) = again {
            self.write(draft, false, window, cx);
            self.begin_typing(window, cx);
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
            Some(_) if self.here == Here::Drafts => Toolbar::new("Draft").inner(),
            Some(_) => Toolbar::new("New email").inner(),
            None => Toolbar::new("").inner(),
        };
        let toolbar = if is_alone { toolbar.lead(back()) } else { toolbar };
        if self.lists_drafts(cx) {
            return self.draft_tools(toolbar, cx);
        }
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
            Place::Spam => tool("to-inbox", INBOX, "Not spam", Change::Move(FolderRole::Inbox), cx),
            Place::Archive | Place::Trash => {
                tool("to-inbox", INBOX, "Move to inbox", Change::Move(FolderRole::Inbox), cx)
            }
            _ => tool("to-archive", Icon::Archive, "Archive (E)", Change::Move(FolderRole::Archive), cx),
        };
        let is_gone = matches!(place, Place::Spam | Place::Trash);
        let trash = match is_gone {
            true => Button::icon_only("to-erase", ERASE, "Delete permanently (Del)")
                .on_click(cx.listener(|this, _, window, cx| this.ask_to_erase(this.meant(cx), window, cx))),
            false => tool("to-trash", Icon::Delete, "Move to trash (Del)", Change::Move(FolderRole::Trash), cx),
        };
        let flag = match is_flagged {
            true => tool("no-flag", Icon::Named("flag"), "Remove flag (S)", Change::Flag(false), cx),
            false => tool("flag", Icon::Named("flag-it"), "Flag (S)", Change::Flag(true), cx),
        };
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
        let toolbar = toolbar.right(archive).right(trash);
        snooze.into_iter().chain(label).fold(toolbar, Toolbar::right).right(flag).right(more)
    }

    /// What is beside the list, or in its place. One takes the place of the other once it is there.
    fn pane(&self, is_alone: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let beside = if let Some(writing) = &self.writing {
            Beside::Writing(writing.clone())
        } else if self.chosen.len() > 1 {
            Beside::Several(match self.lists_drafts(cx) {
                true => many(self.chosen.len(), "draft", "drafts").into(),
                false => many(self.chosen.len(), "conversation", "conversations").into(),
            })
        } else if let Some(open) = &self.open {
            Beside::Open(open.clone())
        } else if let Some(draft) = self.waiting_draft(cx) {
            Beside::Waiting(draft)
        } else {
            Beside::Overview
        };
        let body = Turn::to("mail-pane", beside, window, cx).draw(|beside| self.beside(beside, cx));
        let measure =
            canvas(|place, window, cx| make_room(place.size.width, window.scale_factor(), cx), |_, (), _, _| {});
        let body = div().relative().size_full().child(measure.absolute().inset_0()).child(body);
        screen(self.toolbar(is_alone, cx), body, cx).into_any_element()
    }

    fn beside(&self, beside: &Beside, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        match beside {
            Beside::Writing(writing) => div()
                .id("new-mail")
                .size_full()
                .scrolls()
                .child(
                    div().w_full().max_w(px(780.)).mx_auto().px(px(28.)).pt(px(4.)).pb(px(40.)).child(writing.clone()),
                )
                .into_any_element(),
            Beside::Several(words) => div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .child(ENVELOPE.size(px(56.)))
                .child(div().text_title(&style).child(words.clone()))
                .child(
                    div().text_body(&style).text_color(c.text_secondary).child("Use the buttons above to manage them."),
                )
                .into_any_element(),
            Beside::Open(open) => open.clone().into_any_element(),
            Beside::Waiting(draft) => self.waiting_pane(draft, cx),
            Beside::Overview => Overview::alone(&self.overview),
        }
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
mod writing;

use welcome::Welcome;
use writing::next_of;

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
                return screen(Toolbar::new(MAIL.name), waiting, cx);
            }
        };
        if mailboxes.is_empty() {
            return screen(Toolbar::new(MAIL.name), self.welcome(cx), cx);
        }
        let is_wide = page_width(window, cx) >= wide(THREE);
        let is_searching = !self.words(cx).is_empty();
        let whole = match self.here {
            Here::Settings(topic) if !is_searching => Some(self.settings(topic, window, cx)),
            Here::Assistant if !is_searching => Some(self.assistant.clone().into_any_element()),
            _ => None,
        };
        let shows_one =
            self.open.is_some() || self.writing.is_some() || self.waiting.is_some() || self.chosen.len() > 1;
        let places = Self::places(mailboxes.clone(), window, cx);
        // Each of these is drawn on its own, so that scrolling the list doesn't have the conversation beside it drawn again.
        let list = |is_alone, window: &mut Window, cx: &mut Context<Self>| {
            apart("mail-list", (mailboxes, is_alone), window, cx, |this, (mailboxes, is_alone), window, cx| {
                this.list(mailboxes, *is_alone, window, cx)
            })
        };
        let pane = |is_alone, window: &mut Window, cx: &mut Context<Self>| {
            apart("mail-pane", is_alone, window, cx, |this, is_alone, window, cx| this.pane(*is_alone, window, cx))
        };
        let page = match is_wide {
            // There is no list beside it.
            _ if whole.is_some() && shows_one => pane(true, window, cx).into_any_element(),
            _ if whole.is_some() => div().size_full().children(whole).into_any_element(),
            true => {
                let list = side("mail-list", Edge::Left, LIST, list(false, window, cx), cx).is_page();
                list.lay(pane(false, window, cx), cx).into_any_element()
            }
            false if shows_one => pane(true, window, cx).into_any_element(),
            false => div().size_full().child(list(true, window, cx)).into_any_element(),
        };
        div().size_full().child(with_list(places, page, AfterClick::Goes, window, cx))
    }
}
