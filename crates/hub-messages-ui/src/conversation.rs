//! One chat, from its beginning to who is writing right now.

mod location;
mod locked;

use std::{
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash as _, Hasher as _},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use gpui_kit::base::motion::transition;
use gpui_kit::component::message_scroller::{MessageScroller, MessageScrollerState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, ClipboardItem, Context, Entity, ExternalPaths, FocusHandle, Focusable, FontWeight, Hsla,
    KeyDownEvent, ListAlignment, MouseButton, MouseDownEvent, Pixels, Point, Pose, Role, SharedString, StyleRefinement,
    Subscription, Window, anchored, div, point, posed, px,
};
use hub_app::{Account, DraggedFiles, TasksOf, add_to_do, did_not_work, gone, online, words::listed};
use hub_chat_ui::{
    InChat, Moved, Transcript,
    bubble::{self, Side, WIDTH},
    days::between,
    mood,
    motion::{Held, appear, is_new},
    written::Writings,
};
use hub_client::{
    Session, Source,
    messenger::{Body, ChatKind, ChatView, Content, Delivery, Kept, Message, PollView, Quote},
    protocol::{
        Audience,
        ai::ChatAnswer,
        notices::{Thing, ThingKind},
        to_dos::{self as tasks, Listed, Task},
        wiki::NewWikiMemo,
    },
};
use hub_map_ui::MapView;
use hub_tasks::Instant;
use hub_ui::{
    ActiveStyle, Avatar, Button, Cheer, EmojiPicker, Icon, Link, MenuRows, MessageKeys, Mood, OnGlass, Picked,
    PickedEmoji, Picture, Reachable, StyledText, ToField, ToMessages, cheer, emoji_row, floats_below, foremost, glass,
    high, in_message, messages,
    motion::{Appears, Moves as _, SHINES, USUAL, again_after},
    only_said, pt, region, smooth,
};
use hub_views::chat::{
    self, QUICK, Row, Said, Writer, call_in_words, cut_off, first_name, in_short, others, readers, rows, said_before,
    same_memos, silence, writer_of,
};
use hub_views::emoji::only_emoji;
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::{
    assistants::{ai_face, requests},
    chats::Chats,
    composer::{About, Composer, Sent},
    faces::face,
    group::not_there,
    how_long::HowLong,
    places::Places,
    poll,
    sent::{Files, number},
};

pub const FACE: Pixels = px(32.);
/// Between a face and the bubbles next to it.
const GAP: Pixels = px(10.);
/// How large an emoji is that somebody sent alone.
pub const LONE_EMOJI: f32 = 54.;
/// After this long an emoji is no longer new on its message.
const POP: Duration = Duration::from_millis(420);

pub struct Conversation {
    pub id: Uuid,
    /// There is little room next to messages.
    pub room: Pixels,
    chats: Entity<Chats>,
    files: Entity<Files>,
    pub composer: Entity<Composer>,
    /// The last words about a home that does not answer, for as long as they fade away.
    silence: SharedString,
    /// For a child who needs permission for this chat.
    asking: locked::Asking,
    chat: Option<Arc<ChatView>>,
    rows: Vec<Row>,
    /// When rows appeared that were not there from the beginning.
    born: HashMap<Key, Instant>,
    /// The same for what people answered with an emoji.
    reacted: HashMap<(Uuid, String), Instant>,
    scroller: Entity<MessageScrollerState>,
    keys: MessageKeys,
    /// The messages that came just now, for those who can't see them.
    unread_aloud: Vec<Uuid>,
    held: Held,
    /// What the AI said, or is saying.
    answers: HashMap<Uuid, (Entity<Transcript>, Subscription)>,
    /// What people wrote.
    writings: Writings,
    /// What this person has to do because of a message. Nobody else in the chat sees these.
    tasks: Entity<TasksOf>,
    /// The same as it is drawn at each message.
    noted: HashMap<Uuid, Vec<Task>>,
    /// The small maps with those who share where they are, by the id of the share.
    maps: HashMap<Uuid, Entity<MapView>>,
    /// The share that gets another end at the moment.
    changing: Option<(Uuid, Entity<HowLong>)>,
    /// The number of the last letter that had been seen when the chat was opened.
    new_after: Option<i64>,
    popup: Option<Popup>,
    /// Had the keys until it was closed.
    left: Option<FocusHandle>,
    shining: Option<(Uuid, Instant)>,
    _changes: [Subscription; 5],
}

/// Stands for a row, wherever it moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Message(Uuid),
    Writing,
}

/// What can be done with a message, next to where somebody clicked.
struct Popup {
    message: Message,
    place: Point<Pixels>,
    picker: Option<Entity<EmojiPicker>>,
    only_emoji: bool,
    /// The one of [`QUICK`] that the pointer is on.
    pointed: Option<usize>,
    /// Around all of it, if it was opened from the keyboard.
    focus: Option<FocusHandle>,
}

fn key(row: &Row) -> Option<Key> {
    match row {
        Row::Said(said) => Some(Key::Message(said.message.id)),
        Row::Writing(_) => Some(Key::Writing),
        _ => None,
    }
}

/// Stands for a row on the keyboard. A few of them, such as days, are only known by what they say.
fn number_of(row: &Row) -> u64 {
    let words = match row {
        Row::Said(said) => return number(said.message.id),
        Row::Day(words) | Row::Happened(words) => words.as_str(),
        Row::Beginning | Row::New | Row::Writing(_) => "",
    };
    let mut hasher = DefaultHasher::new();
    (std::mem::discriminant(row), words).hash(&mut hasher);
    hasher.finish()
}

fn reactions_of(row: &Row) -> impl Iterator<Item = (Uuid, &str)> {
    let reactions = row.message().and_then(|message| match &message.body {
        Body::Text { reactions, .. } => Some((message.id, reactions)),
        _ => None,
    });
    reactions.into_iter().flat_map(|(id, reactions)| reactions.iter().map(move |(emoji, _)| (id, emoji.as_str())))
}

impl Conversation {
    pub fn new(id: Uuid, chats: Entity<Chats>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let composer = cx.new(|cx| Composer::new(id, chats.clone(), window, cx));
        let files = cx.new(|cx| Files::new(id, None, cx));
        let places = Places::of(cx);
        let tasks = TasksOf::new(Thing::new(ThingKind::Conversation, id), cx);
        let changes = [
            cx.observe(&tasks, |this, _, cx| this.note_tasks(cx)),
            cx.observe_in(&chats, window, |this, _, window, cx| {
                this.mark_new(window, cx);
                this.arrange(cx);
            }),
            cx.observe(&places, |this, _, cx| {
                if this.has_live_locations() {
                    this.keep_locations(cx);
                    cx.notify();
                }
            }),
            cx.observe(&files, |_, _, cx| cx.notify()),
            cx.subscribe(&composer, |this, _, Sent, cx| {
                this.new_after = None;
                this.arrange(cx);
                this.scroller.update(cx, |scroller, cx| scroller.scroll_to_end(cx));
            }),
        ];
        let mut this = Self {
            id,
            chats,
            files,
            composer,
            silence: SharedString::default(),
            asking: locked::Asking::default(),
            chat: None,
            rows: Vec::new(),
            born: HashMap::new(),
            reacted: HashMap::new(),
            scroller: cx.new(|cx| MessageScrollerState::new(0, cx).with_alignment(ListAlignment::Bottom)),
            keys: MessageKeys::new(cx),
            unread_aloud: Vec::new(),
            held: Held::default(),
            answers: HashMap::new(),
            writings: Writings::default(),
            tasks,
            noted: HashMap::new(),
            maps: HashMap::new(),
            changing: None,
            new_after: None,
            popup: None,
            left: None,
            shining: None,
            room: px(WIDTH),
            _changes: changes,
        };
        this.arrive(cx);
        this
    }

    /// Somebody opens the chat. What is new since the last time gets a line above it.
    pub fn arrive(&mut self, cx: &mut Context<Self>) {
        let chat = self.chats.read(cx).view().chat(self.id).cloned();
        self.new_after = chat.filter(|chat| chat.unread > 0).map(|chat| chat.read);
        self.popup = None;
        self.arrange(cx);
        self.unread_aloud.clear();
    }

    /// What comes while nobody looks gets a line above it as well.
    fn mark_new(&mut self, window: &Window, cx: &App) {
        let chats = self.chats.read(cx);
        let Some(chat) = chats.view().chat(self.id).filter(|chat| chat.unread > 0) else { return };
        // What was said while the app was closed comes in several steps, and the line stays above the first.
        let catches_up = self.new_after.is_none() && chats.is_catching_up();
        if catches_up || !window.is_window_active() {
            self.new_after = Some(chat.read);
        }
    }

    /// Finds out what changed and only touches that.
    fn arrange(&mut self, cx: &mut Context<Self>) {
        let chats = self.chats.read(cx);
        let Some(chat) = chats.view().chat(self.id).cloned() else {
            cx.notify();
            return;
        };
        let new = rows(&chat, chats.writers(&chat), self.new_after, &ZonedDateTime::now(), region());
        let is_first = self.chat.is_none();
        if self.chat.as_ref().is_some_and(|before| before.locked != chat.locked) {
            // Somebody else is in it now, or it was allowed.
            self.asking = locked::Asking::NotYet;
        }
        self.chat = Some(chat);

        let start = new.iter().zip(&self.rows).take_while(|(a, b)| a == b).count();
        let rest = new.len().min(self.rows.len()) - start;
        let end = new.iter().rev().zip(self.rows.iter().rev()).take(rest).take_while(|(a, b)| a == b).count();
        let (old_end, new_end) = (self.rows.len() - end, new.len() - end);
        if start == old_end && start == new_end {
            self.keep_locations(cx);
            cx.notify();
            return;
        }
        for row in &new[start..new_end] {
            if let Some(message) = row.message()
                && let Some((transcript, _)) = self.answers.get(&message.id)
                && let Some(answer) = answer_in(message)
            {
                transcript.update(cx, |this, cx| this.set_answer(&answer, message.at, message.number.is_none(), cx));
            }
        }
        if !is_first {
            // Older messages come in as well. The answer of an AI gets its number once all of it is there.
            let numbers = self.rows.iter().filter_map(|row| row.message()?.number);
            let newest = numbers.max().unwrap_or_default();
            let came = new[start..new_end].iter().filter_map(Row::message);
            let came = came.filter(|message| !message.is_mine && message.number.is_some_and(|number| number > newest));
            self.unread_aloud.extend(came.map(|message| message.id));
            let known: HashSet<Key> = self.rows.iter().filter_map(key).collect();
            for key in new[start..new_end].iter().filter_map(key).filter(|key| !known.contains(key)) {
                self.born.insert(key, Instant::now());
            }
            let before: HashSet<(Uuid, &str)> = self.rows[start..old_end].iter().flat_map(reactions_of).collect();
            let now: HashSet<(Uuid, &str)> = new[start..new_end].iter().flat_map(reactions_of).collect();
            // Those of a message that is new come along with it.
            let came = now.difference(&before).filter(|(message, _)| known.contains(&Key::Message(*message)));
            let came: Vec<_> = came.map(|(message, emoji)| ((*message, (*emoji).to_owned()), Instant::now())).collect();
            self.reacted.retain(|_, since| since.elapsed() < POP);
            self.reacted.extend(came);
        }
        let is_same_length = old_end == new_end && {
            let (old, new) = (&self.rows[start..old_end], &new[start..new_end]);
            old.iter().zip(new).all(|(old, new)| old.is_like(new))
        };
        self.rows = new;
        self.scroller.update(cx, |scroller, cx| {
            if is_same_length {
                scroller.remeasure_items(start..new_end, cx);
            } else {
                scroller.splice(start..old_end, new_end - start, cx);
            }
        });
        self.keep_locations(cx);
        cx.notify();
    }

    /// Everything the AI said in one message, drawn like in its own chat.
    fn answer_of(&mut self, message: &Message, cx: &mut Context<Self>) -> Option<Entity<Transcript>> {
        if let Some((transcript, _)) = self.answers.get(&message.id) {
            return Some(transcript.clone());
        }
        let answer = answer_in(message)?;
        let (this, id) = (cx.weak_entity(), message.id);
        // Whoever presses a button in an answer says something, and wants to see what comes of it.
        let ask = move |words: String, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.chats.read(cx).say(this.id, words.as_str());
                this.new_after = None;
                this.arrange(cx);
                this.scroller.update(cx, |scroller, cx| scroller.scroll_to_end(cx));
            });
        };
        let within = InChat { chat: self.id, is_ours: message.home.is_none(), ask: Rc::new(ask) };
        let transcript = cx.new(|cx| Transcript::of_answer(within, &answer, message.at, message.number.is_none(), cx));
        let changes = cx.subscribe(&transcript, move |this, _, moved, cx| {
            match moved {
                Moved::Hold => this.held.begin(&this.scroller, cx),
                _ => this.measure(id, cx),
            }
            cx.notify();
        });
        self.answers.insert(message.id, (transcript.clone(), changes));
        Some(transcript)
    }

    fn note_tasks(&mut self, cx: &mut Context<Self>) {
        let mut now: HashMap<Uuid, Vec<Task>> = HashMap::new();
        for one in self.tasks.read(cx).all() {
            if let Some(message) = message_of(one) {
                now.entry(message).or_default().push(one.task.clone());
            }
        }
        let before = std::mem::replace(&mut self.noted, now);
        let all: HashSet<Uuid> = before.keys().chain(self.noted.keys()).copied().collect();
        for message in all.into_iter().filter(|message| before.get(message) != self.noted.get(message)) {
            self.measure(message, cx);
        }
    }

    /// The list measures a message once, so it has to hear when one has another height.
    fn measure(&self, message: Uuid, cx: &mut Context<Self>) {
        if let Some(place) = chat::find(&self.rows, message) {
            self.scroller.update(cx, |scroller, cx| scroller.remeasure_items(place..place + 1, cx));
        }
    }

    /// Has a screen reader say what came. In the background, the notifications of the system do that.
    fn read_aloud(&mut self, window: &mut Window) {
        let came = std::mem::take(&mut self.unread_aloud);
        if !window.is_window_active() {
            return;
        }
        // Whoever was away for a while hears how many there are, and not all of them.
        const FEW: usize = 3;
        if came.len() > FEW {
            return window.announce(format!("{} new messages", came.len()));
        }
        for message in self.rows.iter().filter_map(Row::message).filter(|message| came.contains(&message.id)) {
            window.announce(format!("{}: {}", writer_of(message), in_short(message)));
        }
    }

    /// Tells the others how far this person has read, as long as they are looking at the newest messages.
    fn look(&self, window: &Window, cx: &mut Context<Self>) {
        let Some(chat) = &self.chat else { return };
        if !window.is_window_active() || chat.unread == 0 || self.scroller.read(cx).is_scrolled_up() {
            return;
        }
        if let Some(last) = chat.messages.iter().filter_map(|message| message.number).max() {
            let (chats, id) = (self.chats.clone(), self.id);
            cx.defer(move |cx| chats.read(cx).read(id, last));
        }
    }

    pub fn lead_to(&mut self, message: Uuid, cx: &mut Context<Self>) {
        if let Some(place) = chat::find(&self.rows, message) {
            // A little above it, so that it does not stick to the edge.
            self.scroller.update(cx, |scroller, cx| scroller.scroll_to_item(place.saturating_sub(2), cx));
            self.shining = Some((message, Instant::now()));
            cx.notify();
            again_after(SHINES, cx);
        }
    }

    // Doing something with a message

    fn react(&mut self, message: &Message, emoji: &str, cx: &mut Context<Self>) {
        let Body::Text { reactions, .. } = &message.body else { return };
        let me = self.chats.read(cx).me();
        let is_mine = |people: &Vec<_>| me.is_some_and(|me| people.contains(&me));
        let has_it = reactions.iter().any(|(other, people)| other == emoji && is_mine(people));
        let emoji = (!has_it).then(|| emoji.to_owned());
        self.chats.read(cx).say(self.id, Content::React { message: message.id, emoji });
        self.close_popup(cx);
    }

    fn poll(&self, message: &Message, poll: &PollView, cx: &mut Context<Self>) -> Option<AnyElement> {
        let me = self.chats.read(cx).me();
        let can_vote = message.number.is_some() && !self.is_gone();
        let vote = me.filter(|_| can_vote).map(|me| {
            let (chats, chat, message, poll) = (self.chats.clone(), self.id, message.id, poll.clone());
            move |place: usize, _: &mut Window, cx: &mut App| {
                let options = poll.after_click(me, place);
                chats.read(cx).say(chat, Content::Vote { message, options, text: String::new() });
            }
        });
        Some(poll::options(message, poll, self.chat.as_ref()?, me, vote, cx))
    }

    fn answer(&mut self, message: &Message, window: &mut Window, cx: &mut Context<Self>) {
        let name = if message.is_mine { "yourself".into() } else { writer_of(message).into() };
        let about = About::Answer { message: message.id, name, text: in_short(message).into() };
        self.composer.update(cx, |composer, cx| composer.go_about(about, window, cx));
        self.close_popup(cx);
    }

    fn edit(&mut self, message: &Message, window: &mut Window, cx: &mut Context<Self>) {
        if let Body::Text { text, .. } = &message.body {
            let about = About::Edit { message: message.id, text: text.clone().into() };
            self.composer.update(cx, |composer, cx| composer.go_about(about, window, cx));
        }
        self.close_popup(cx);
    }

    fn take_back(&mut self, message: &Message, cx: &mut Context<Self>) {
        if let Body::Text { files, .. } = &message.body {
            let ids = files.iter().flat_map(|file| [Some(file.id), file.preview.as_ref().map(|preview| preview.id)]);
            let ids: Vec<Uuid> = ids.flatten().collect();
            let (session, chat) = (Account::session(cx), self.id);
            online(cx, async move {
                for id in ids {
                    if let Err(error) = session.take_back_chat_file(chat, id).await {
                        tracing::warn!(%error, "a file could not be taken back");
                    }
                }
            })
            .detach();
        }
        self.chats.read(cx).say(self.id, Content::TakeBack { message: message.id });
        self.close_popup(cx);
    }

    fn open_popup(&mut self, message: &Message, place: Point<Pixels>, only_emoji: bool, cx: &mut Context<Self>) {
        // Nobody can answer something that is not there yet, or not any more.
        if message.number.is_some() && matches!(message.body, Body::Text { .. }) && !self.is_gone() {
            let message = message.clone();
            self.popup = Some(Popup { message, place, picker: None, only_emoji, pointed: None, focus: None });
            cx.notify();
        }
    }

    /// The same with the keyboard, below the bubble and on its side of the chat.
    fn open_popup_of(&mut self, row: u64, around: Bounds<Pixels>, cx: &mut Context<Self>) -> bool {
        let message = self.rows.iter().filter_map(Row::message).find(|message| number(message.id) == row);
        let Some(message) = message.cloned() else { return false };
        let x = if message.is_mine { around.right() - px(20.) } else { around.left() + FACE + GAP + px(20.) };
        self.open_popup(&message, point(x, around.bottom()), false, cx);
        if let Some(popup) = &mut self.popup {
            popup.focus = Some(cx.focus_handle());
        }
        true
    }

    fn close_popup(&mut self, cx: &mut Context<Self>) {
        self.left = self.popup.take().and_then(|popup| popup.focus);
        cx.notify();
    }

    /// The keys go back to the message whose menu was closed, unless they went to something else, such as the field for an
    /// answer.
    fn come_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.left.take().is_some_and(|left| left.contains_focused(window, cx)) {
            cx.defer_in(window, |this, window, cx| this.keys.focus(window, cx));
        }
    }

    fn show_all_emoji(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picker = cx.new(|cx| EmojiPicker::new(window, cx));
        cx.subscribe(&picker, |this, _, PickedEmoji(emoji), cx| {
            if let Some(message) = this.popup.as_ref().map(|popup| popup.message.clone()) {
                this.react(&message, emoji, cx);
            }
        })
        .detach();
        if let Some(popup) = &mut self.popup {
            window.focus(&picker.focus_handle(cx), cx);
            popup.picker = Some(picker);
        }
        cx.notify();
    }

    fn is_gone(&self) -> bool {
        self.chat.as_ref().is_some_and(|chat| chat.gone)
    }

    // Drawing

    fn row(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.rows.get(index).cloned() else { return div().into_any_element() };
        let is_last = index + 1 == self.rows.len();
        let before = index.checked_sub(1).and_then(|before| self.rows.get(before));
        let gap = match (&row, before) {
            (Row::Said(said), _) if !said.opens => 3.,
            (Row::Said(_) | Row::Writing(_), Some(Row::Said(_))) => 14.,
            (Row::Happened(_), Some(Row::Happened(_))) => 2.,
            (Row::Beginning, _) => 8.,
            (Row::Day(_), _) => 22.,
            _ => 12.,
        };
        let born = key(&row).and_then(|key| self.born.get(&key).copied());
        let before_it = row.message().map(|message| {
            let writer = (!message.is_mine).then(|| writer_of(message));
            match &message.body {
                Body::Text { answers, files, poll, .. } => {
                    said_before(writer.as_deref(), answers.as_ref(), files, poll.is_some())
                }
                _ => said_before(writer.as_deref(), None, &[], false),
            }
        });
        let number_of_row = number_of(&row);
        // The place of a row changes when older ones come in.
        let id = row.message().map_or(index as u64, |message| number(message.id));
        let content = match row {
            Row::Beginning => self.beginning(cx),
            Row::Day(day) => between(day.into(), cx),
            Row::New => new_line(cx),
            Row::Happened(words) => aside(words.into(), cx),
            Row::Said(said) if answer_in(&said.message).is_some() => {
                let next = self.rows[index + 1..].iter().find_map(|row| match &row.message()?.body {
                    Body::Text { text, answer: None, .. } => Some(SharedString::from(text.clone())),
                    _ => None,
                });
                self.answered(&said, next, window, cx)
            }
            Row::Said(said) => self.said(&said, window, cx),
            Row::Writing(writers) => self.writing(&writers, cx),
        };
        let line = div().w_full().flex().justify_center().px(px(24.)).pt(px(gap));
        let content = self.keys.row(number_of_row, div().w_full().children(before_it.map(only_said)).child(content));
        let block = div().w_full().max_w(px(WIDTH)).child(content);
        let line = line.when(is_last, |this| this.pb(px(18.))).child(appear(id, block, born));
        // What comes at the end pushes the others up. In between, it makes room for itself.
        smooth(("line", id)).as_list().opens(is_new(born) && !is_last).child(line).into_any_element()
    }

    fn beginning(&self, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let Some(chat) = &self.chat else { return div().into_any_element() };
        let names: Vec<&str> = others(chat).map(|member| first_name(&member.name)).collect();
        let who = match (chat.kind, names.as_slice()) {
            (_, []) => "Notes to yourself, synced to all your devices.".to_owned(),
            (ChatKind::Direct, [name, ..]) => match others(chat).find_map(|member| member.home.as_ref()) {
                Some(home) => format!("This is the start of your chat with {name} from {home}."),
                None => format!("This is the start of your chat with {name}."),
            },
            (_, names) => format!("With {}.", listed(names)),
        };
        let secret = format!("Messages are end-to-end encrypted. Only {} can read them.", readers(chat));
        div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(36.))
            .pb(px(12.))
            .child(face(chat, px(84.), cx))
            .child(div().mt(px(16.)).text_subtitle(&style).text_as_large_as(pt(27.)).child(chat.title.clone()))
            .child(div().mt(px(6.)).text_body(&style).text_color(c.text_secondary).child(who))
            .child(
                div()
                    .mt(px(12.))
                    .max_w_full()
                    .flex()
                    .gap(px(7.))
                    .text_caption(&style)
                    .text_color(c.text_tertiary)
                    .child(div().flex_none().pt(px(2.)).child(Icon::Lock.size(px(12.))))
                    .child(div().min_w_0().child(secret)),
            )
            .into_any_element()
    }

    /// Why the photo that somebody chose for the group did not get to the others, until they click it away.
    fn photo_trouble(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let words = self.chats.read(cx).photo_trouble(self.id)?;
        let style = cx.style();
        let trouble = div().id("photo-trouble").w_full().pb(px(8.)).text_caption(&style);
        let forget = cx.listener(|this, _, _, cx| {
            let id = this.id;
            this.chats.update(cx, |chats, cx| chats.forget_photo_trouble(id, cx));
        });
        Some(trouble.text_color(style.colors.critical).on_click(forget).child(words))
    }

    /// Something the AI said. `next` is what somebody wrote after it.
    fn answered(
        &mut self,
        said: &Said,
        next: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = cx.style();
        let message = &said.message;
        let id = number(message.id);
        let Some(transcript) = self.answer_of(message, cx) else { return div().into_any_element() };
        let (reactions, answers) = match &message.body {
            Body::Text { reactions, answers, .. } => (reactions.as_slice(), answers.as_ref()),
            _ => (&[][..], None),
        };
        let reactions = (!reactions.is_empty()).then(|| self.reactions(message, reactions, cx));
        let quote = answers.map(|quote| self.quote(quote, id, false, cx));
        let whole = transcript.update(cx, |this, cx| {
            this.goes_on_with(next);
            this.whole((said.opens, said.closes), reactions, window, cx)
        });
        let group = SharedString::from(format!("said-{id}"));
        let tools = self.tools(message, group.clone(), cx);
        let open = {
            let message = message.clone();
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                this.open_popup(&message, event.position, false, cx);
            })
        };
        let is_lit = self.is_lit(message.id);
        let name = said.is_named.then(|| {
            div()
                // It is said before each of the messages.
                .aria_hidden()
                .h(high(22.))
                .pl(px(16.))
                .text_caption(&style)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(self.ai_color(message, cx))
                .child(writer_of(message))
        });
        // It thinks and speaks while its answer grows.
        let doing = mood(transcript.read(cx).doing());
        // At the beginning, so that it stays where it is while the answer grows.
        let face = div()
            .flex_none()
            .w(FACE)
            .when(said.is_named, |this| this.pt(px(22.)))
            .when(said.opens, |this| this.child(ai_face(id, message.home.as_deref(), FACE, doing, cx)));
        let words = div()
            .id(("answer-of", id))
            .relative()
            .flex_1()
            .min_w_0()
            .max_w(bubble::widest(&style) + px(60.))
            .on_mouse_down(MouseButton::Right, open)
            .when(is_lit, |this| {
                let light = div().absolute().inset_0().rounded(px(18.)).bg(style.colors.selected);
                this.child(div().absolute().inset(px(-8.)).child(light.shines("light", cx)))
            })
            .children(quote.map(|quote| div().max_w(px(420.)).ml(px(-6.)).pb(px(6.)).child(quote)))
            .child(whole);
        let line = div().group(group).w_full().flex().items_center().gap(px(6.)).child(words).child(tools);
        let column = div().flex_1().min_w_0().flex().flex_col().children(name).child(line);
        div().w_full().flex().items_start().gap(GAP).child(face).child(column).into_any_element()
    }

    /// Of the name of whoever said this. That of another home has the colour of its home.
    fn ai_color(&self, message: &Message, cx: &App) -> Hsla {
        let c = &cx.style().colors;
        message.home.as_ref().map_or(c.accent_text, |home| c.of_name(home))
    }

    /// Whether somebody was just led to this message.
    fn is_lit(&self, message: Uuid) -> bool {
        self.shining.is_some_and(|(shining, since)| shining == message && since.elapsed() < SHINES)
    }

    fn said(&mut self, said: &Said, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let message = &said.message;
        let id = number(message.id);
        let side = match (message.is_mine, message.is_ai) {
            (true, _) => Side::Mine,
            (_, true) => Side::Ai,
            _ => Side::Theirs,
        };
        let is_direct = self.chat.as_ref().is_some_and(|chat| chat.kind == ChatKind::Direct && !chat.has_ai());
        let group = SharedString::from(format!("said-{id}"));

        let (reactions, kept) = match &message.body {
            Body::Text { reactions, kept, .. } => (reactions.as_slice(), kept.as_slice()),
            _ => (&[][..], &[][..]),
        };
        let reactions = (!reactions.is_empty()).then(|| self.reactions(message, reactions, cx));
        let has_reactions = reactions.is_some();
        // On the side of the bubble, and what comes next makes room for them.
        let is_mine = message.is_mine;
        let below = |it: AnyElement| div().w_full().flex().when(is_mine, |this| this.justify_end()).child(it);
        let reactions = smooth(("reactions", id)).children(reactions.map(below));
        let kept: Vec<_> = same_memos(kept).into_iter().map(|kept| self.kept(&kept, cx)).collect();
        let tasks: Vec<_> = if self.noted.contains_key(&message.id) {
            TasksOf::lines(&self.tasks, |one| message_of(one) == Some(message.id), cx)
        } else {
            Vec::new()
        };
        let tasks = (!tasks.is_empty()).then(|| {
            let tasks = tasks.into_iter().map(|task| div().pt(px(6.)).child(task));
            let all = div().max_w(bubble::widest(&style)).px(px(16.)).flex().flex_col().children(tasks);
            below(all.into_any_element())
        });
        let tasks = smooth(("tasks", id)).children(tasks);
        let bubble = self.bubble(said, side, window, cx);
        let tools = self.tools(message, group.clone(), cx);

        let note = said.note.clone().map(|note| {
            let has_failed = matches!(
                message.body,
                Body::Text { delivery: Delivery::Failed, .. } | Body::Location { delivery: Delivery::Failed, .. }
            );
            div()
                .flex()
                .gap(px(8.))
                .px(px(16.))
                .pt(px(if has_reactions { 2. } else { 5. }))
                .text_caption(&style)
                .text_color(if has_failed { c.critical } else { c.text_tertiary })
                .child(note)
                .when(has_failed, |this| {
                    let message = message.id;
                    let deal = |again| {
                        cx.listener(move |this: &mut Self, _: &gpui_kit::ClickEvent, _, cx| {
                            this.chats.read(cx).deal_with_failed(message, again);
                        })
                    };
                    this.child(Link::new(("again", id), "Try again", deal(true))).child(Link::new(
                        ("give-up", id),
                        "Delete",
                        deal(false),
                    ))
                })
        });
        let name = said.is_named.then(|| {
            let color = match side {
                Side::Ai => self.ai_color(message, cx),
                _ => c.of_name(&message.name),
            };
            div()
                .aria_hidden()
                .pl(px(16.))
                .pb(px(4.))
                .text_caption(&style)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color)
                .child(writer_of(message))
        });
        // Every message says when it was once somebody points at it.
        let time = said.note.is_none().then(|| {
            div()
                .flex_none()
                .text_caption(&style)
                .text_color(c.text_tertiary)
                .opacity(0.)
                .group_hover(group.clone(), |this| this.opacity(1.))
                .child(said.time.clone())
        });
        let line = div()
            .group(group)
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .when(message.is_mine, |this| this.flex_row_reverse())
            .child(bubble)
            .child(tools)
            .children(time);
        // Next to the last bubble, not next to what is under it.
        let has_front = !is_mine && !is_direct;
        let front = has_front.then(|| {
            div().flex_none().w(FACE).flex().flex_col().justify_end().when(said.closes, |this| {
                this.child(match side {
                    Side::Ai => ai_face(id, message.home.as_deref(), FACE, Default::default(), cx),
                    _ => Avatar::new(message.name.clone()).of(message.person).size(FACE).into_any_element(),
                })
            })
        });
        let beside = if has_front { FACE + GAP } else { px(0.) };
        div()
            .w_full()
            .flex()
            .flex_col()
            .children(name.map(|name| div().pl(beside).child(name)))
            .child(div().w_full().flex().gap(GAP).children(front).child(line))
            .child(
                div()
                    .w_full()
                    .pl(beside)
                    .flex()
                    .flex_col()
                    .map(|this| if is_mine { this.items_end() } else { this.items_start() })
                    .child(reactions)
                    .children(kept)
                    .child(tasks)
                    .child(smooth(("note", id)).children(note.map(|note| below(note.into_any_element())))),
            )
            .into_any_element()
    }

    fn bubble(&mut self, said: &Said, side: Side, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let message = &said.message;
        let id = number(message.id);
        let corners = bubble::corners(side, said.opens, said.closes);
        let is_lit = self.is_lit(message.id);
        let is_mine = side == Side::Mine;
        let open = {
            let message = message.clone();
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                this.open_popup(&message, event.position, false, cx);
            })
        };
        let love = {
            let message = message.clone();
            cx.listener(move |this, event: &gpui_kit::ClickEvent, _, cx| {
                if event.click_count() == 2 && message.number.is_some() && !this.is_gone() {
                    this.react(&message, QUICK[0], cx);
                }
            })
        };
        let frame =
            div().id(("bubble", id)).max_w(bubble::widest(&style)).min_w_0().on_mouse_down(MouseButton::Right, open);
        let (text, edited, answers, files, heard, poll, unknown) = match &message.body {
            Body::Location { sharing, .. } => {
                let card = in_message(is_mine, cx, |cx| self.location(message, sharing, cx));
                let is_on_its_way = message.number.is_none();
                return frame
                    .relative()
                    .children(is_lit.then(|| bubble::light(corners, cx)))
                    .child(bubble::background(side, corners, cx))
                    .when(is_on_its_way, |this| this.opacity(0.7))
                    .child(div().relative().child(card))
                    .into_any_element();
            }
            Body::Text { text, edited, answers, files, heard, poll, unknown, .. } => {
                (text, *edited, answers, files, heard, poll, unknown)
            }
            Body::Call { .. } => {
                let (video, words) = call_in_words(message).unwrap_or_default();
                let says = in_message(is_mine, cx, |cx| {
                    let icon = Icon::Named(if video { "video-call" } else { "call" }).size(px(20.)).plain();
                    div()
                        .relative()
                        .flex()
                        .items_center()
                        .gap(px(9.))
                        .child(icon.text_color(cx.style().colors.text))
                        .child(div().min_w_0().child(words))
                });
                return frame
                    .relative()
                    .children(is_lit.then(|| bubble::light(corners, cx)))
                    .child(bubble::background(side, corners, cx))
                    .px(px(14.))
                    .py(px(8.))
                    .text_body(&style)
                    .child(says)
                    .into_any_element();
            }
            body => {
                let words = match body {
                    Body::TakenBack if message.is_mine => "You deleted this message",
                    Body::TakenBack => "This message was deleted",
                    Body::Unknown => "This message isn't supported by this version of the app",
                    _ => "This message can't be read on this device",
                };
                let radius = px(18.);
                return frame
                    .px(px(14.))
                    .py(px(8.))
                    .rounded(radius)
                    .border_1()
                    .border_dashed()
                    .border_color(c.control_border)
                    .text_body(&style)
                    .text_color(c.text_tertiary)
                    .child(words)
                    .into_any_element();
            }
        };
        if files.is_empty()
            && answers.is_none()
            && poll.is_none()
            && let Some(emoji) = only_emoji(text)
        {
            return frame.p(px(4.)).on_click(love).child(emoji_row(emoji, pt(LONE_EMOJI))).into_any_element();
        }

        let is_on_its_way = message.number.is_none();
        let room = self.room;
        self.writings.hug(bubble::room_for_words(room, &style));
        let says = in_message(is_mine, cx, |cx| {
            let style = cx.style();
            let c = &style.colors;
            let files = self.files.update(cx, |all, cx| all.of(files, heard, id, room, window, cx));
            let quote = answers.as_ref().map(|quote| self.quote(quote, id, is_mine, cx));
            let words = (!text.trim().is_empty()).then(|| {
                let edited = edited.then(|| div().text_caption(&style).text_color(c.text_secondary).child("edited"));
                div().px(bubble::BESIDE).py(px(8.)).child(self.writings.draw(id, text, cx)).children(edited)
            });
            let poll = poll.as_ref().and_then(|poll| self.poll(message, poll, cx));
            // Somebody has an app that can do more. What it is stands there in words.
            let unknown = unknown.iter().map(|words| {
                let why = "Not supported by this version of the app";
                div()
                    .m(px(6.))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(14.))
                    .bg(c.control)
                    .child(div().text_body(&style).child(words.clone()))
                    .child(div().text_caption(&style).text_color(c.text_secondary).child(why))
            });
            div()
                .relative()
                .flex()
                .flex_col()
                .children(quote)
                .children(files)
                .children(words)
                .children(poll)
                .children(unknown)
        });
        frame
            .relative()
            .on_click(love)
            .children(is_lit.then(|| bubble::light(corners, cx)))
            .child(bubble::background(side, corners, cx))
            .when(is_on_its_way, |this| this.opacity(0.7))
            .child(says)
            .into_any_element()
    }

    fn quote(&self, quote: &Quote, id: u64, is_mine: bool, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let message = quote.message;
        let bar = if is_mine { c.text.opacity(0.55) } else { c.of_name(&quote.name) };
        div()
            .id(("quote", id))
            .role(Role::Button)
            .aria_label("Go to the original message")
            .m(px(6.))
            .mb(px(-2.))
            .flex()
            .gap(px(9.))
            .pl(px(9.))
            .pr(px(12.))
            .py(px(6.))
            .rounded(px(14.))
            .bg(c.control)
            .hover(|this| this.bg(c.control_hover))
            .reachable(cx)
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.lead_to(message, cx);
            }))
            .child(div().flex_none().w(px(3.)).rounded_full().bg(bar))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .letters(style.metrics.body)
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(first_name(&quote.name).to_owned()))
                    .child(
                        div()
                            .text_color(c.text_secondary)
                            .line_clamp(2)
                            .child(quote.text.split_whitespace().collect::<Vec<_>>().join(" ")),
                    ),
            )
            .into_any_element()
    }

    /// Next to a message, for as long as the pointer is over it.
    fn tools(&self, message: &Message, group: SharedString, cx: &mut Context<Self>) -> AnyElement {
        if message.number.is_none() || !matches!(message.body, Body::Text { .. }) || self.is_gone() {
            return div().into_any_element();
        }
        let style = cx.style();
        let id = number(message.id);
        let popup = |only_emoji: bool| {
            let message = message.clone();
            cx.listener(move |this: &mut Self, event: &gpui_kit::ClickEvent, _, cx| {
                this.open_popup(&message, event.position(), only_emoji, cx);
            })
        };
        let answer = {
            let message = message.clone();
            cx.listener(move |this: &mut Self, _: &gpui_kit::ClickEvent, window, cx| this.answer(&message, window, cx))
        };
        let is_open = self.popup.as_ref().is_some_and(|popup| popup.message.id == message.id);
        div()
            .flex()
            .flex_none()
            .text_color(style.colors.text_secondary)
            .when(!is_open, |this| this.opacity(0.).group_hover(group, |this| this.opacity(1.)))
            // The menu has both of them, too.
            .when(self.room >= bubble::ROOM_FOR_TOOLS, |this| {
                let react = Button::icon_only(("react", id), Icon::Named("react"), "React").on_click(popup(true));
                let answer = Button::icon_only(("answer", id), Icon::Reply, "Reply").on_click(answer);
                this.child(react.without_tab()).child(answer.without_tab())
            })
            .child(Button::icon_only(("more", id), Icon::More, "More").on_click(popup(false)).without_tab())
            .into_any_element()
    }

    fn reactions(
        &self,
        message: &Message,
        reactions: &[(String, Vec<hub_client::messenger::Address>)],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let me = self.chats.read(cx).me();
        let mut all_words = Vec::new();
        let pills = reactions.iter().enumerate().map(|(index, (emoji, people))| {
            let is_mine = me.is_some_and(|me| people.contains(&me));
            let id = number(message.id).wrapping_add(index as u64);
            // It goes by the time, because the list forgets what is out of view.
            let is_new = self.reacted.get(&(message.id, emoji.clone())).is_some_and(|since| since.elapsed() < POP);
            let cheers = cheer(Cheer::Hearts, usize::from(is_new && emoji == QUICK[0]), pt(18.));
            let picture = Picture::as_sent(emoji).size(pt(16.)).flex().items_center().justify_center();
            let picture = if is_new { picture.pops("emoji") } else { posed("emoji", picture) };
            let sign =
                div().relative().flex().items_center().justify_center().size(pt(18.)).child(picture).children(cheers);
            let (message, chosen) = (message.clone(), emoji.clone());
            let names = people.iter().filter_map(|person| Some(first_name(&self.chat.as_ref()?.member(*person)?.name)));
            let words = format!("{emoji} from {}", names.collect::<Vec<_>>().join(", "));
            all_words.push(words.clone());
            div()
                .id(("reaction", id))
                .role(Role::Button)
                .aria_label(words)
                .flex()
                .items_center()
                .gap(px(5.))
                .h(high(26.))
                .px(px(8.))
                .rounded_full()
                .bg(c.flyout)
                .border_1()
                .border_color(if is_mine { c.accent } else { c.edge })
                .shadow_sm()
                .hover(|this| this.border_color(c.accent))
                .reachable(cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.react(&message, &chosen, cx);
                }))
                .child(sign)
                .when(people.len() > 1, |this| {
                    this.child(div().text_caption(&style).text_color(c.text).child(people.len().to_string()))
                })
        });
        let pills: Vec<_> = pills.collect();
        div()
            .relative()
            .flex()
            .gap(px(4.))
            .mt(px(-7.))
            .px(px(10.))
            // The buttons aren't read with the message.
            .child(only_said(all_words.join(", ")))
            .children(pills)
            .into_any_element()
    }

    /// What AIs made a memo of. Whoever is in the chat can take it back, for all of them at once.
    fn kept(&self, kept: &[&Kept], cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let [first, ..] = kept else { return div().into_any_element() };
        let (id, memos) = (number(first.memo), kept.iter().map(|kept| kept.memo).collect::<Vec<_>>());
        // Each of them keeps it for its own home.
        let homes: Vec<String> = match &self.chat {
            Some(chat) if chat.homes.len() > 1 => {
                let homes = chat.homes.iter().filter(|home| kept.iter().any(|kept| kept.by.home == home.key));
                homes.map(|home| home.name.clone()).collect()
            }
            _ => Vec::new(),
        };
        let group = SharedString::from(format!("kept-{id}"));
        let can_change = !self.is_gone() && self.chat.as_ref().is_some_and(|chat| chat.has_ai());
        let forget = cx.listener(move |this: &mut Self, _: &gpui_kit::ClickEvent, _, cx| {
            for memo in &memos {
                this.chats.read(cx).say(this.id, Content::Forget { memo: *memo });
            }
        });
        div()
            .group(group.clone())
            .max_w(bubble::widest(&style))
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(16.))
            .pt(px(4.))
            .text_caption(&style)
            .text_color(c.text_tertiary)
            .child(Icon::Named("bookmark").size(px(13.)).text_color(c.accent_text))
            .child(div().min_w_0().line_clamp(2).child(match homes.is_empty() {
                true => first.text.clone(),
                false => format!("{} · {}", first.text, homes.join(", ")),
            }))
            .when(can_change, |this| {
                let button =
                    Button::icon_only(("forget", id), Icon::Close, "Delete from memory").small().on_click(forget);
                this.child(div().flex_none().opacity(0.).group_hover(group, |this| this.opacity(1.)).child(button))
            })
            .appears(("kept", id))
            .into_any_element()
    }

    /// Asks what somebody has to do because of a message.
    fn add_to_do(&self, message: &Message, window: &mut Window, cx: &mut App) {
        let Some(chat) = &self.chat else { return };
        // They make a task of it, so only the beginning of a long one is of use.
        const LONGEST: usize = 100;
        let words = match &message.body {
            Body::Text { text, .. } => text.lines().find(|line| !line.trim().is_empty()).unwrap_or_default().trim(),
            _ => "",
        };
        let words = if words.chars().count() > LONGEST { "" } else { words };
        let source = tasks::Source {
            thing: Thing::new(ThingKind::Conversation, format!("{}@{}", self.id, message.id)),
            title: chat.title.clone(),
            // The chat has its own members, and none of the lists has exactly the same.
            audience: Audience::Private,
        };
        add_to_do(source, words, window, cx);
    }

    fn writing(&self, writers: &[Writer], cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let is_ai = writers.iter().all(|writer| writer.is_ai);
        let side = if is_ai { Side::Ai } else { Side::Theirs };
        let names: Vec<&str> = writers.iter().map(|writer| first_name(&writer.name)).collect();
        let words = match names.as_slice() {
            [name] => format!("{name} is typing…"),
            [] => String::new(),
            names => format!("{} are typing…", listed(names)),
        };
        let front = match writers {
            [writer] if writer.is_ai => ai_face(0, writer.home.as_deref(), FACE, (Mood::Thinking, 0), cx),
            writers => {
                let writer = writers.iter().find(|writer| !writer.is_ai);
                let name = writer.map(|writer| writer.name.clone()).unwrap_or_default();
                Avatar::new(name).of(writer.and_then(|writer| writer.person)).size(FACE).into_any_element()
            }
        };
        div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(front)
            .child(
                div()
                    .relative()
                    .px(px(16.))
                    .py(px(10.))
                    .child(bubble::background(side, bubble::corners(side, true, true), cx))
                    .child(div().relative().child(bubble::dots(style.colors.text_secondary))),
            )
            .child(div().text_caption(&style).text_color(style.colors.text_tertiary).child(words))
            .into_any_element()
    }

    fn popup(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Popup { message, place, picker, only_emoji, pointed, focus } = self.popup.as_ref()?;
        let style = cx.style();
        let c = &style.colors;
        let radius = px(20.);
        let surface = || div().rounded(radius).on_glass(glass(radius).thick(0.6)).occlude();
        let quick = QUICK.iter().enumerate().map(|(index, emoji)| {
            let message = message.clone();
            div()
                .id(("quick", index))
                .flex()
                .items_center()
                .justify_center()
                .size(px(42.))
                .rounded_full()
                .hover(|this| this.bg(c.subtle_hover))
                .as_button(*emoji, cx)
                .on_hover(cx.listener(move |this, is_on_it: &bool, _, cx| {
                    let Some(popup) = &mut this.popup else { return };
                    if *is_on_it {
                        popup.pointed = Some(index);
                    } else if popup.pointed == Some(index) {
                        popup.pointed = None;
                    }
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _, _, cx| this.react(&message, emoji, cx)))
                .child(
                    posed(("quick-emoji", index), Picture::as_sent(emoji).size(pt(28.)))
                        .at(if *pointed == Some(index) { Pose::REST.scaled(1.18) } else { Pose::REST }, USUAL),
                )
        });
        let bar = surface()
            .rounded_full()
            .p(px(5.))
            .flex()
            .items_center()
            .children(quick.collect::<Vec<_>>())
            .child(
                div()
                    .id("all-emoji")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(42.))
                    .rounded_full()
                    .text_color(c.text_secondary)
                    .hover(|this| this.bg(c.subtle_hover))
                    .as_button("More emoji", cx)
                    .on_click(cx.listener(|this, _, window, cx| this.show_all_emoji(window, cx)))
                    .child(Icon::Add.size(px(16.))),
            )
            .into_any_element();

        type Act = fn(&mut Conversation, &Message, &mut Window, &mut Context<Conversation>);
        let mut acts: Vec<(&str, Act)> = vec![("Reply", |this, message, window, cx| this.answer(message, window, cx))];
        if let Body::Text { text, files, .. } = &message.body {
            if !text.is_empty() {
                acts.push(("Copy", |this, message, _, cx| {
                    if let Body::Text { text, .. } = &message.body {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    }
                    this.close_popup(cx);
                }));
                acts.push(("Add to memories", |this, message, _, cx| {
                    if let Body::Text { text, .. } = &message.body {
                        add_to_memories(text.clone(), cx);
                    }
                    this.close_popup(cx);
                }));
            }
            acts.push(("Add to To-do", |this, message, window, cx| {
                this.close_popup(cx);
                this.add_to_do(message, window, cx);
            }));
            if !files.is_empty() {
                acts.push(("Save", |this, message, _, cx| {
                    if let Body::Text { files, .. } = &message.body {
                        this.files.update(cx, |all, cx| files.iter().for_each(|file| all.save(file, cx)));
                    }
                    this.close_popup(cx);
                }));
            }
            if message.is_mine && !text.is_empty() {
                acts.push(("Edit", |this, message, window, cx| this.edit(message, window, cx)));
            }
        }
        if message.is_mine {
            acts.push(("Delete for everyone", |this, message, _, cx| this.take_back(message, cx)));
        }
        let (rows, acts): (Vec<_>, Vec<Act>) = acts.into_iter().map(|(name, act)| (Picked::from(name), act)).unzip();
        let last = rows.len() - 1;
        let rows = rows.into_iter().enumerate().map(|(index, row)| match message.is_mine && index == last {
            true => row.divided(),
            false => row,
        });
        let (this, about) = (cx.weak_entity(), message.clone());
        let rows = MenuRows::new(rows.collect(), move |index, window, cx| {
            let _ = this.update(cx, |this, cx| acts[index](this, &about, window, cx));
        });
        let rows = if focus.is_some() { rows.takes_keys() } else { rows };
        // As round as every menu, and with the same room around its rows.
        let menu = div().rounded(px(12.)).on_glass(glass(px(12.)).thick(0.6)).occlude().min_w(px(196.)).p(px(5.));
        let menu = menu.child(rows);
        let content = div()
            .id("message-popup")
            .role(Role::Group)
            .aria_label("Message options")
            .when_some(focus.as_ref(), |this, focus| this.track_focus(focus))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    // Before it closes, or for a moment the keyboard would be nowhere.
                    this.keys.focus(window, cx);
                    this.close_popup(cx);
                }
            }))
            .flex()
            .flex_col()
            .gap(px(7.))
            .when(message.is_mine, |this| this.items_end())
            .map(|this| match picker {
                Some(picker) => this.child(surface().p(px(14.)).child(picker.clone())),
                None => this.child(bar).when(!only_emoji, |this| this.child(menu)),
            })
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_popup(cx)))
            .fades_out(("popup", number(message.id)));
        // One's own messages are at the right edge, so theirs opens to the left.
        let anchor = if message.is_mine { gpui_kit::Anchor::TopRight } else { gpui_kit::Anchor::TopLeft };
        let _ = window;
        let place = point(place.x, place.y + px(10.));
        Some(
            foremost(anchored().anchor(anchor).position(place).snap_to_window_with_margin(px(10.)).child(content), 2)
                .into_any_element(),
        )
    }
}

/// What the AI said in a message. Before it could show anything, that was only words.
fn answer_in(message: &Message) -> Option<Arc<ChatAnswer>> {
    match &message.body {
        Body::Text { answer: Some(answer), .. } => Some(answer.clone()),
        Body::Text { text, .. } if message.is_ai => Some(Arc::new(ChatAnswer::from(text.clone()))),
        _ => None,
    }
}

/// The message that somebody has to do this because of.
fn message_of(task: &Listed) -> Option<Uuid> {
    task.about.as_ref()?.id_and_part().1?.parse().ok()
}

pub fn aside(words: SharedString, cx: &App) -> AnyElement {
    let style = cx.style();
    let words = div().text_caption(&style).text_color(style.colors.text_tertiary).text_center().child(words);
    div().w_full().flex().justify_center().child(words).into_any_element()
}

fn new_line(cx: &App) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let line = || div().flex_1().h(px(1.)).bg(c.accent.opacity(0.35));
    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(12.))
        .child(line())
        .child(div().text_caption(&style).font_weight(FontWeight::SEMIBOLD).text_color(c.accent_text).child("New"))
        .child(line())
        .into_any_element()
}

/// Keeps the words of a message in the wiki of whoever selects this, where only they and their assistant see them.
fn add_to_memories(text: String, cx: &mut App) {
    const OF: Audience = Audience::Private;
    let session = Account::session(cx);
    let memo = online(cx, async move { session.add_wiki_memo(&NewWikiMemo { of: OF, text }).await });
    cx.spawn(async move |cx| {
        let memo = memo.await;
        cx.update(|cx| match memo {
            Ok(memo) => {
                let back = async move |session: Session| session.delete_wiki_memo(OF, memo.id).await.map(drop);
                gone("Added to your memories", back, cx)
            }
            Err(error) => did_not_work("Couldn't add this to your memories.", &error, cx),
        });
    })
    .detach();
}

impl Render for Conversation {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        self.look(window, cx);
        self.read_aloud(window);
        self.come_back(window, cx);
        self.born.retain(|_, since| since.elapsed() < Duration::from_secs(1));
        let this = cx.entity();
        // This cannot be done while the list draws its rows.
        let folding: Vec<Uuid> = self
            .answers
            .iter()
            .filter_map(|(id, (transcript, _))| {
                transcript.update(cx, |transcript, _| transcript.folding()).map(|_| *id)
            })
            .collect();
        for message in folding {
            self.measure(message, cx);
            window.request_animation_frame();
        }
        self.held.keep(&self.scroller, window, cx);
        let popup = self.popup(window, cx);
        let trouble = self.files.update(cx, |files, cx| files.trouble(cx));
        let photo_trouble = self.photo_trouble(cx);
        let ended = match self.chat.as_deref() {
            Some(chat) if chat.kind == ChatKind::Direct && (chat.gone || cut_off(chat).is_some()) => {
                let home = others(chat).next().and_then(|other| other.home.as_deref()).unwrap_or("the other home");
                Some(format!("Your home is no longer connected with {home}. You can still read old messages."))
            }
            Some(chat) if chat.gone => {
                Some("You're no longer in this chat. You can still read old messages.".to_owned())
            }
            _ => None,
        };
        let requests =
            self.chat.as_deref().filter(|_| ended.is_none()).map_or_else(Vec::new, |chat| requests(chat, cx));
        let not_there = self.chat.as_deref().filter(|_| ended.is_none()).and_then(|chat| not_there(chat, cx));
        let not_there = not_there.map(|words| div().pb(px(10.)).child(words));
        let locked = if ended.is_none() { self.locked(cx) } else { None };
        let silence = self.chat.as_deref().filter(|_| ended.is_none()).and_then(silence);
        if let Some(words) = &silence {
            self.silence = words.clone().into();
        }
        let shown = transition("silence", if silence.is_some() { 1.0_f32 } else { 0. }, USUAL.transition(), window, cx);
        let silence = (shown > 0.).then(|| {
            div().w_full().h(px(26.) * shown).overflow_hidden().opacity(shown).child(
                div()
                    .h(high(26.))
                    .flex()
                    .justify_center()
                    .gap(px(7.))
                    .text_caption(&style)
                    .text_color(c.text_tertiary)
                    .child(div().flex_none().pt(px(1.)).child(Icon::Home.size(px(14.)).text_color(c.text_tertiary)))
                    .child(div().min_w_0().truncate().child(self.silence.clone())),
            )
        });
        let bottom = match ended {
            Some(ended) => div()
                .relative()
                .w_full()
                .rounded(px(25.))
                .child(glass(px(25.)))
                .child(
                    div()
                        .relative()
                        .px(px(20.))
                        .py(px(15.))
                        .text_center()
                        .text_body(&style)
                        .text_color(c.text_secondary)
                        .child(ended),
                )
                .into_any_element(),
            None => self.composer.clone().into_any_element(),
        };
        let shown = MessageScroller::new("messages", self.scroller.clone(), move |index, window, cx| {
            this.update(cx, |this, cx| this.row(index, window, cx))
        })
        .with_row_style(StyleRefinement::default().pb(px(0.)).px(px(0.)))
        .with_jump_button_label("Jump to latest");
        let inside = || div().w_full().max_w(px(WIDTH));
        let below = div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .px(px(24.))
            .pb(px(16.))
            .children(trouble.map(|trouble| inside().occlude().child(trouble)))
            .children(photo_trouble.map(|trouble| inside().occlude().child(trouble)))
            .child(inside().children(requests).children(not_there).children(locked).children(silence).child(bottom));
        let (glow, line) = (c.selected, c.selected_border);
        let shown = messages("all", &self.scroller, shown, hub_chat_ui::look::jump(&style));
        let on_open = {
            let this = cx.weak_entity();
            move |row, around, _: &mut Window, cx: &mut App| {
                this.update(cx, |this, cx| this.open_popup_of(row, around, cx)).unwrap_or_default()
            }
        };
        let rows = self.rows.iter().map(|row| Some(number_of(row)));
        let shown = self.keys.around(rows, &self.scroller, shown, on_open, window, cx);
        div()
            .id("conversation")
            .on_action(cx.listener(|this, _: &ToMessages, window, cx| this.keys.begin(window, cx)))
            .on_action(cx.listener(|this, ToField(typed): &ToField, window, cx| {
                this.composer.update(cx, |composer, cx| composer.type_in(typed.clone(), window, cx));
            }))
            .role(Role::Group)
            .aria_label(self.chat.as_ref().map(|chat| chat.title.clone()).unwrap_or_default())
            .size_full()
            .flex()
            .flex_col()
            .rounded(style.metrics.card_radius)
            .drag_over::<ExternalPaths>(move |this, _, _, _| this.bg(glow).border_1().border_color(line))
            .drag_over::<DraggedFiles>(move |this, _, _, _| this.bg(glow).border_1().border_color(line))
            .on_drop(cx.listener(|this, files: &DraggedFiles, window, cx| {
                this.composer.update(cx, |composer, cx| composer.add_from_hub(files, window, cx));
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                let files = paths.paths().iter().filter(|path| path.is_file()).cloned().map(Source::File).collect();
                this.composer.update(cx, |composer, cx| composer.add(files, window, cx));
            }))
            .child(floats_below(shown, below))
            .children(popup)
    }
}
