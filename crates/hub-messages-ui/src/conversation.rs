//! One chat, from its beginning to who is writing right now.

mod location;

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

use gpui_kit::base::SelectableText;
use gpui_kit::component::{
    message_scroller::{MessageScroller, MessageScrollerState},
    text::{TextView, TextViewState},
};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, Entity, ExternalPaths, Focusable, FontWeight, HighlightStyle,
    ListAlignment, MouseButton, MouseDownEvent, Pixels, Point, Role, SharedString, StyleRefinement, Subscription,
    Window, anchored, deferred, div, point, px,
};
use hub_app::{Account, DraggedFiles, HomeAssistant, failure, online, open, words::length};
use hub_chat_ui::{
    bubble::{self, Side, WIDTH},
    days::between,
    look,
    motion::appear,
};
use hub_client::{
    Source,
    messenger::{Attachment, Body, ChatKind, ChatView, Content, Delivery, Message, Quote},
};
use hub_elements_ui::{ready, with_figures};
use hub_map_ui::MapView;
use hub_ui::{
    ActiveStyle, Avatar, Button, EmojiPicker, Icon, Link, PickedEmoji, StyledText, colors_of, glass, motion::Rise,
    progress_ring, progress_ring_on,
};
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::{
    chats::Chats,
    composer::{About, Composer, Sent},
    faces::{ai_face, face, others},
    how_long::HowLong,
    photo,
    pictures::Pictures,
    rows::{self, QUICK, Row, Said, Writer, call_in_words, first_name, in_short, is_only_emoji, links, rows},
};

const FACE: Pixels = px(32.);
/// How long a message shines after somebody was led to it.
const SHINING: Duration = Duration::from_millis(1600);

pub struct Conversation {
    pub id: Uuid,
    /// There is little room next to messages.
    pub room: Pixels,
    chats: Entity<Chats>,
    pictures: Entity<Pictures>,
    pub composer: Entity<Composer>,
    chat: Option<Arc<ChatView>>,
    rows: Vec<Row>,
    /// When rows appeared that were not there from the beginning.
    born: HashMap<Key, Instant>,
    scroller: Entity<MessageScrollerState>,
    /// What the AI said, laid out.
    texts: HashMap<Uuid, Entity<TextViewState>>,
    /// The small maps with those who share where they are, by the id of the share.
    maps: HashMap<Uuid, Entity<MapView>>,
    /// The share that gets another end at the moment.
    changing: Option<(Uuid, Entity<HowLong>)>,
    /// The number of the last letter that had been seen when the chat was opened.
    new_after: Option<i64>,
    popup: Option<Popup>,
    shining: Option<(Uuid, Instant)>,
    viewing: Option<Attachment>,
    saving: HashSet<Uuid>,
    trouble: Option<SharedString>,
    since: Instant,
    _changes: [Subscription; 3],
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
}

fn key(row: &Row) -> Option<Key> {
    match row {
        Row::Said(said) => Some(Key::Message(said.message.id)),
        Row::Writing(_) => Some(Key::Writing),
        _ => None,
    }
}

fn number(id: Uuid) -> u64 {
    id.as_u128() as u64
}

impl Conversation {
    pub fn new(id: Uuid, chats: Entity<Chats>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let composer = cx.new(|cx| Composer::new(id, chats.clone(), window, cx));
        let pictures = Pictures::of(cx);
        let changes = [
            cx.observe(&chats, |this, _, cx| this.arrange(cx)),
            cx.observe(&pictures, |_, _, cx| cx.notify()),
            cx.subscribe(&composer, |this, _, Sent, cx| {
                this.new_after = None;
                this.arrange(cx);
                this.scroller.update(cx, |scroller, cx| scroller.scroll_to_end(cx));
            }),
        ];
        let mut this = Self {
            id,
            chats,
            pictures,
            composer,
            chat: None,
            rows: Vec::new(),
            born: HashMap::new(),
            scroller: cx.new(|cx| MessageScrollerState::new(0, cx).with_alignment(ListAlignment::Bottom)),
            texts: HashMap::new(),
            maps: HashMap::new(),
            changing: None,
            new_after: None,
            popup: None,
            shining: None,
            viewing: None,
            saving: HashSet::new(),
            trouble: None,
            since: Instant::now(),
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
    }

    /// Finds out what changed and only touches that.
    fn arrange(&mut self, cx: &mut Context<Self>) {
        let chats = self.chats.read(cx);
        let Some(chat) = chats.view().chat(self.id).cloned() else {
            cx.notify();
            return;
        };
        let new = rows(&chat, chats.writers(&chat), self.new_after, &ZonedDateTime::now());
        let is_first = self.chat.is_none();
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
            if let Some(Message { id, body: Body::Text { text, .. }, .. }) = row.message()
                && let Some(state) = self.texts.get(id)
            {
                state.update(cx, |state, cx| state.set_text(text, cx));
            }
        }
        if !is_first {
            let known: HashSet<Key> = self.rows.iter().filter_map(key).collect();
            for key in new[start..new_end].iter().filter_map(key).filter(|key| !known.contains(key)) {
                self.born.insert(key, Instant::now());
            }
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
        if let Some(place) = rows::find(&self.rows, message) {
            // A little above it, so that it does not stick to the edge.
            self.scroller.update(cx, |scroller, cx| scroller.scroll_to_item(place.saturating_sub(2), cx));
            self.shining = Some((message, Instant::now()));
            cx.notify();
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

    fn answer(&mut self, message: &Message, window: &mut Window, cx: &mut Context<Self>) {
        let name = if message.is_mine { "yourself".into() } else { first_name(&message.name).to_owned().into() };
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

    /// Saves a file among the downloads and shows it there.
    fn save(&mut self, file: &Attachment, cx: &mut Context<Self>) {
        if !self.saving.insert(file.id) {
            return;
        }
        let (session, chat, id, sent) = (Account::session(cx), self.id, file.id, file.into());
        let folder = dirs::download_dir().or_else(dirs::home_dir).unwrap_or_else(std::env::temp_dir);
        let path = free_path(&folder, &file.name);
        let answer = online(cx, async move {
            session.save_chat_file(chat, &sent, &path).await?;
            Ok::<_, hub_client::Error>(path)
        });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.saving.remove(&id);
                match answer {
                    Ok(path) => cx.reveal_path(&path),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// Something from Photos or Files is dropped here. Files in chats are locked with keys of their own, so it takes the
    /// way over this computer.
    fn take_in(&mut self, files: &DraggedFiles, window: &mut Window, cx: &mut Context<Self>) {
        let brought = files.bring(cx);
        cx.spawn_in(window, async move |this, cx| {
            let brought = brought.await;
            this.update_in(cx, |this, window, cx| match brought {
                Ok(paths) => {
                    let files = paths.into_iter().map(Source::File).collect();
                    this.composer.update(cx, |composer, cx| composer.add(files, window, cx));
                }
                Err(error) => {
                    failure(&error, cx);
                }
            })
        })
        .detach();
    }

    /// Shows a file in the program this person likes to use for it. Programs are only saved, so that nothing somebody
    /// sent starts with a single click.
    fn open(&mut self, file: &Attachment, cx: &mut Context<Self>) {
        if open::is_program(&file.name) {
            return self.save(file, cx);
        }
        if !self.saving.insert(file.id) {
            return;
        }
        let (session, chat, id, sent) = (Account::session(cx), self.id, file.id, file.into());
        let fetch = async move |path: std::path::PathBuf| session.save_chat_file(chat, &sent, &path).await;
        let opened = open::open(id, &file.name, fetch, cx);
        cx.spawn(async move |this, cx| {
            let opened = opened.await;
            this.update(cx, |this, cx| {
                this.saving.remove(&id);
                this.trouble = opened.err().map(|error| failure(&error, cx));
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn open_popup(&mut self, message: &Message, place: Point<Pixels>, only_emoji: bool, cx: &mut Context<Self>) {
        // Nobody can answer something that is not there yet, or not any more.
        if message.number.is_some() && matches!(message.body, Body::Text { .. }) && !self.is_gone() {
            self.popup = Some(Popup { message: message.clone(), place, picker: None, only_emoji });
            cx.notify();
        }
    }

    fn close_popup(&mut self, cx: &mut Context<Self>) {
        self.popup = None;
        cx.notify();
    }

    fn show_all_emoji(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picker = cx.new(|cx| EmojiPicker::new(window, cx));
        cx.subscribe(&picker, |this, _, PickedEmoji(emoji), cx| {
            if let Some(popup) = this.popup.take() {
                this.react(&popup.message, emoji, cx);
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
        let content = match row {
            Row::Beginning => self.beginning(cx),
            Row::Day(day) => between(day, cx),
            Row::New => new_line(cx),
            Row::Happened(words) => aside(words, cx),
            Row::Said(said) => self.said(&said, window, cx),
            Row::Writing(writers) => self.writing(&writers, window, cx),
        };
        let line = div().w_full().flex().justify_center().px(px(24.)).pt(px(gap));
        let block = div().w_full().max_w(px(WIDTH)).child(content);
        line.when(is_last, |this| this.pb(px(18.))).child(appear(block, born, px(14.), window, cx)).into_any_element()
    }

    fn beginning(&self, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let Some(chat) = &self.chat else { return div().into_any_element() };
        let names: Vec<&str> = others(chat).map(|member| first_name(&member.name)).collect();
        let who = match (chat.kind, names.as_slice()) {
            (_, []) => "Notes to yourself. They are on all your devices.".to_owned(),
            (ChatKind::Direct, [name, ..]) => format!("This is where you and {name} talk."),
            (_, [names @ .., last]) if !names.is_empty() => format!("With {} and {last}.", names.join(", ")),
            (_, [name, ..]) => format!("With {name}."),
        };
        let secret = match chat.has_ai() {
            true => {
                format!("Sealed on your devices. Only the people here and {} can read it.", HomeAssistant::called(cx))
            }
            false => "Sealed on your devices. Only the people here can read it, not even the hub.".to_owned(),
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(36.))
            .pb(px(12.))
            .child(face(chat, px(84.), cx))
            .child(div().mt(px(16.)).text_subtitle(&style).text_size(px(27.)).child(chat.title.clone()))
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

        let reactions = match &message.body {
            Body::Text { reactions, .. } => reactions.as_slice(),
            _ => &[],
        };
        let reactions = (!reactions.is_empty()).then(|| self.reactions(message, reactions, cx));
        let has_reactions = reactions.is_some();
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
                .px(px(8.))
                .pt(px(if has_reactions { 2. } else { 5. }))
                .text_caption(&style)
                .text_size(px(11.5))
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
                Side::Ai => c.accent_text,
                _ if style.dark => colors_of(&message.name).0,
                _ => colors_of(&message.name).1,
            };
            div()
                .pl(px(16.))
                .pb(px(4.))
                .text_caption(&style)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color)
                .child(first_name(&message.name).to_owned())
        });
        let line = div()
            .group(group)
            .w_full()
            .flex()
            .items_center()
            .gap(px(6.))
            .when(message.is_mine, |this| this.flex_row_reverse())
            .child(bubble)
            .child(tools);
        let column = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .map(|this| if message.is_mine { this.items_end() } else { this.items_start() })
            .children(name)
            .child(line)
            .children(reactions)
            .children(note);
        let front = (!message.is_mine && !is_direct).then(|| {
            // Next to the last bubble, not next to the time under it.
            let below = if said.note.is_some() { px(22.) } else { px(0.) };
            div().flex_none().w(FACE).flex().flex_col().justify_end().pb(below).when(said.closes, |this| {
                this.child(match side {
                    Side::Ai => ai_face(id, FACE, false),
                    _ => Avatar::new(message.name.clone()).of(message.person).size(FACE).into_any_element(),
                })
            })
        });
        div().w_full().flex().gap(px(10.)).children(front).child(column).into_any_element()
    }

    fn bubble(&mut self, said: &Said, side: Side, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let message = &said.message;
        let id = number(message.id);
        let corners = bubble::corners(side, said.opens, said.closes);
        let lit = match self.shining {
            Some((shining, since)) if shining == message.id && since.elapsed() < SHINING => {
                window.request_animation_frame();
                1. - since.elapsed().as_secs_f32() / SHINING.as_secs_f32()
            }
            _ => 0.,
        };
        let ink = if side == Side::Mine { c.on_said } else { c.text };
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
            div().id(("bubble", id)).max_w(px(bubble::WIDEST)).min_w_0().on_mouse_down(MouseButton::Right, open);
        let (text, edited, answers, files) = match &message.body {
            Body::Location { sharing, .. } => {
                let card = self.location(message, sharing, side, cx);
                let is_on_its_way = message.number.is_none();
                return frame
                    .relative()
                    .child(bubble::background(side, corners, lit, cx))
                    .when(is_on_its_way, |this| this.opacity(0.7))
                    .child(div().relative().text_color(ink).child(card))
                    .into_any_element();
            }
            Body::Text { text, edited, answers, files, .. } => (text, *edited, answers, files),
            Body::Call { .. } => {
                return frame
                    .relative()
                    .child(bubble::background(side, corners, lit, cx))
                    .px(px(14.))
                    .py(px(8.))
                    .text_body(&style)
                    .text_color(ink)
                    .child(div().relative().child(call_in_words(message).unwrap_or_default()))
                    .into_any_element();
            }
            body => {
                let words = match body {
                    Body::TakenBack if message.is_mine => "You took this back",
                    Body::TakenBack => "Taken back",
                    _ => "Update the app to read this message",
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
        if files.is_empty() && answers.is_none() && is_only_emoji(text) {
            return frame
                .text_emoji()
                .text_size(px(46.))
                .line_height(px(58.))
                .px(px(4.))
                .on_click(love)
                .child(text.trim().to_owned())
                .into_any_element();
        }

        let is_on_its_way = message.number.is_none();
        let pictures: Vec<&Attachment> = files.iter().filter(|file| file.is_picture() || file.is_video()).collect();
        let others: Vec<&Attachment> = files.iter().filter(|file| !file.is_picture() && !file.is_video()).collect();
        let has_words = !text.trim().is_empty();
        let photos = (!pictures.is_empty()).then(|| self.photos(&pictures, id, window, cx));
        let quote = answers.as_ref().map(|quote| self.quote(quote, id, side, cx));
        let words = has_words.then(|| self.words(message, text, ink, cx));
        frame
            .relative()
            .on_click(love)
            .child(bubble::background(side, corners, lit, cx))
            .when(is_on_its_way, |this| this.opacity(0.7))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .text_color(ink)
                    .children(quote)
                    .children(photos)
                    .children(others.into_iter().map(|file| self.file(file, side, cx)).collect::<Vec<_>>())
                    .children(words.map(|words| {
                        div().px(px(15.)).py(px(9.)).child(words).when(edited, |this| {
                            this.child(
                                div()
                                    .text_caption(&style)
                                    .text_size(px(11.))
                                    .text_color(ink.opacity(0.6))
                                    .child("edited"),
                            )
                        })
                    })),
            )
            .into_any_element()
    }

    fn words(&mut self, message: &Message, text: &str, ink: gpui_kit::Hsla, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let (size, height) = (look::text_size(&style), px(22.));
        if message.is_ai {
            let state =
                self.texts.entry(message.id).or_insert_with(|| cx.new(|cx| TextViewState::markdown(&ready(text), cx)));
            return with_figures(TextView::new(state))
                .selectable(true)
                .style(look::markdown(&style, cx))
                .text_size(size)
                .line_height(height)
                .text_color(ink)
                .into_any_element();
        }
        let links = links(text);
        let shown = HighlightStyle {
            underline: Some(gpui_kit::UnderlineStyle { thickness: px(1.), color: None, wavy: false }),
            ..HighlightStyle::default()
        };
        let pages: Vec<AnyElement> = links
            .iter()
            .take(3)
            .enumerate()
            .map(|(index, range)| {
                let url = text[range.clone()].to_owned();
                let name = url.split("://").nth(1).unwrap_or(&url).split('/').next().unwrap_or_default().to_owned();
                div()
                    .id(("page", index))
                    .role(Role::Link)
                    .aria_label(format!("Open {name}"))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .px(px(10.))
                    .h(px(30.))
                    .rounded(px(10.))
                    .bg(ink.opacity(0.09))
                    .hover(|this| this.bg(ink.opacity(0.16)))
                    .cursor_pointer()
                    .text_size(px(13.))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        cx.open_url(&url);
                    })
                    .child(Icon::Globe.size(px(14.)))
                    .child(name)
                    .into_any_element()
            })
            .collect();
        div()
            .text_size(size)
            .line_height(height)
            .child(
                SelectableText::new(("words", number(message.id)), text.to_owned())
                    .in_paint_order()
                    .highlights(links.iter().map(|range| (range.clone(), shown))),
            )
            .when(!pages.is_empty(), |this| {
                this.child(div().flex().flex_wrap().gap(px(6.)).pt(px(7.)).pb(px(3.)).children(pages))
            })
            .into_any_element()
    }

    fn quote(&self, quote: &Quote, id: u64, side: Side, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let message = quote.message;
        let (ink, bar) = match side {
            Side::Mine => (c.on_said, c.on_said.opacity(0.55)),
            _ => (c.text, if style.dark { colors_of(&quote.name).0 } else { colors_of(&quote.name).1 }),
        };
        div()
            .id(("quote", id))
            .role(Role::Button)
            .aria_label("Go to the message this one answers")
            .m(px(6.))
            .mb(px(-2.))
            .flex()
            .gap(px(9.))
            .pl(px(9.))
            .pr(px(12.))
            .py(px(6.))
            .rounded(px(14.))
            .bg(ink.opacity(0.08))
            .hover(|this| this.bg(ink.opacity(0.13)))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.lead_to(message, cx);
            }))
            .child(div().flex_none().w(px(3.)).rounded_full().bg(bar))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(13.))
                    .line_height(px(18.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(first_name(&quote.name).to_owned()))
                    .child(
                        div()
                            .text_color(ink.opacity(0.75))
                            .line_clamp(2)
                            .child(quote.text.split_whitespace().collect::<Vec<_>>().join(" ")),
                    ),
            )
            .into_any_element()
    }

    fn photos(&self, files: &[&Attachment], id: u64, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        const LARGE: (f32, f32) = (360., 340.);
        // The edges of the page, a face, and the button beside the message are not for pictures.
        let fit = ((self.room.as_f32() - 130.) / LARGE.0).clamp(0.3, 1.);
        let small = 172. * fit;
        let chat = self.id;
        let round = px(16.);
        let one = |index: usize, file: &Attachment, width: f32, height: f32, cx: &mut Context<Self>| {
            let picture = photo::photo(chat, file, false, round, &self.pictures, window, cx);
            let play = file.is_video().then(|| self.play_mark(file, height));
            let file = file.clone();
            div()
                .id(("photo", id.wrapping_add(index as u64)))
                .role(Role::Button)
                .aria_label(format!("Open {}", file.name))
                .relative()
                .flex_none()
                .w(px(width))
                .h(px(height))
                .rounded(round)
                .overflow_hidden()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if file.is_video() {
                        this.open(&file, cx);
                    } else {
                        this.viewing = Some(file.clone());
                    }
                    cx.notify();
                }))
                .child(picture)
                .children(play)
        };
        let place = div().p(px(4.)).flex().flex_wrap().gap(px(4.));
        match files {
            [file] => {
                let (width, height) = file.shape.unwrap_or((4, 3));
                let (width, height) = (width.max(1) as f32, height.max(1) as f32);
                let scale = (LARGE.0 / width).min(LARGE.1 / height) * fit;
                // Very long ones are cut off instead of becoming a thin line.
                let (width, height) = ((width * scale).max(140. * fit), (height * scale).max(110. * fit));
                place.child(one(0, file, width, height, cx)).into_any_element()
            }
            files => {
                let is_odd = files.len() % 2 == 1;
                let tiles: Vec<_> = files
                    .iter()
                    .enumerate()
                    .map(|(index, file)| {
                        let is_wide = is_odd && index == 0;
                        one(index, file, if is_wide { small * 2. + 4. } else { small }, small, cx)
                    })
                    .collect();
                place.w(px(small * 2. + 12.)).children(tiles).into_any_element()
            }
        }
    }

    /// Says that a tile is a video, how long it is, and that it is on its way to the player.
    fn play_mark(&self, file: &Attachment, height: f32) -> AnyElement {
        let size = if height > 200. { 64. } else { 48. };
        let ink = gpui_kit::hsla(0.07, 0.2, 0.12, 1.);
        let face = if self.saving.contains(&file.id) {
            div().child(progress_ring_on(("coming", number(file.id)), px(size * 0.42), ink))
        } else {
            // A triangle looks centred when it is a little to the right.
            div().pl(px(size * 0.05)).child(Icon::Play.size(px(size * 0.36)).plain().text_color(ink))
        };
        let time = file.seconds.map(|seconds| {
            div()
                .absolute()
                .right(px(9.))
                .bottom(px(9.))
                .px(px(8.))
                .py(px(2.))
                .rounded_full()
                .bg(gpui_kit::black().opacity(0.55))
                .text_size(px(11.5))
                .line_height(px(17.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(gpui_kit::white())
                .child(length(seconds as f32))
        });
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .size(px(size))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(gpui_kit::white().opacity(0.92))
                    .shadow_lg()
                    .child(face),
            )
            .children(time)
            .into_any_element()
    }

    fn file(&self, file: &Attachment, side: Side, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let ink = if side == Side::Mine { c.on_said } else { c.text };
        let icon = match file.media.split('/').next() {
            Some("video") => Icon::Video,
            Some("image") => Icon::Attach,
            _ => Icon::File,
        };
        let is_saving = self.saving.contains(&file.id);
        let (open, shown) = (file.clone(), file.clone());
        div()
            .id(("sent-file", number(file.id)))
            .role(Role::Button)
            .aria_label(format!("Open {}", file.name))
            .m(px(5.))
            .flex()
            .items_center()
            .gap(px(12.))
            .w(px(290.))
            .pl(px(12.))
            .pr(px(6.))
            .h(px(58.))
            .rounded(px(15.))
            .bg(ink.opacity(0.07))
            .hover(|this| this.bg(ink.opacity(0.12)))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.open(&open, cx);
            }))
            .child(match is_saving {
                true => progress_ring(("saving", number(file.id)), px(22.), cx).into_any_element(),
                false => icon.size(px(20.)).into_any_element(),
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_size(px(14.)).line_height(px(19.)).truncate().child(file.name.clone()))
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(ink.opacity(0.65))
                            .child(hub_app::words::size(file.size as i64)),
                    ),
            )
            .child(Button::icon_only(("save", number(file.id)), Icon::Download, "Save it").on_click(cx.listener(
                move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.save(&shown, cx);
                },
            )))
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
            .when(self.room >= px(560.), |this| {
                this.child(Button::icon_only(("react", id), Icon::Named("react"), "React").on_click(popup(true)))
                    .child(Button::icon_only(("answer", id), Icon::Reply, "Answer").on_click(answer))
            })
            .child(Button::icon_only(("more", id), Icon::More, "More").on_click(popup(false)))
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
        let pills = reactions.iter().enumerate().map(|(index, (emoji, people))| {
            let is_mine = me.is_some_and(|me| people.contains(&me));
            let (message, chosen) = (message.clone(), emoji.clone());
            let names = people.iter().filter_map(|person| Some(first_name(&self.chat.as_ref()?.member(*person)?.name)));
            let names: Vec<&str> = names.collect();
            div()
                .id(("reaction", number(message.id).wrapping_add(index as u64)))
                .role(Role::Button)
                .aria_label(format!("{emoji} from {}", names.join(", ")))
                .flex()
                .items_center()
                .gap(px(5.))
                .h(px(26.))
                .px(px(8.))
                .rounded_full()
                .bg(c.flyout)
                .border_1()
                .border_color(if is_mine { c.accent } else { c.card_border })
                .shadow_sm()
                .cursor_pointer()
                .hover(|this| this.border_color(c.accent))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.react(&message, &chosen, cx);
                }))
                .child(div().text_emoji().text_size(px(15.)).line_height(px(20.)).child(emoji.clone()))
                .when(people.len() > 1, |this| {
                    this.child(div().text_caption(&style).text_color(c.text).child(people.len().to_string()))
                })
        });
        div()
            .relative()
            .flex()
            .gap(px(4.))
            .mt(px(-7.))
            .px(px(10.))
            .children(pills.collect::<Vec<_>>())
            .into_any_element()
    }

    fn writing(&self, writers: &[Writer], window: &Window, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        window.request_animation_frame();
        let is_ai = writers.iter().all(|writer| writer.is_ai);
        let side = if is_ai { Side::Ai } else { Side::Theirs };
        let names: Vec<&str> = writers.iter().map(|writer| first_name(&writer.name)).collect();
        let words = match names.as_slice() {
            [name] => format!("{name} is writing"),
            [names @ .., last] => format!("{} and {last} are writing", names.join(", ")),
            [] => String::new(),
        };
        let front = match writers {
            [writer] if writer.is_ai => ai_face(0, FACE, true),
            writers => {
                let writer = writers.iter().find(|writer| !writer.is_ai);
                let name = writer.map(|writer| writer.name.clone()).unwrap_or_default();
                Avatar::new(name).of(writer.and_then(|writer| writer.person)).size(FACE).into_any_element()
            }
        };
        let time = if cx.reduce_motion() { 0. } else { self.since.elapsed().as_secs_f32() };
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
                    .child(bubble::background(side, bubble::corners(side, true, true), 0., cx))
                    .child(div().relative().child(bubble::dots(style.colors.text_secondary, time))),
            )
            .child(div().text_caption(&style).text_color(style.colors.text_tertiary).child(words))
            .into_any_element()
    }

    fn popup(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Popup { message, place, picker, only_emoji } = self.popup.as_ref()?;
        let style = cx.style();
        let c = &style.colors;
        let radius = px(20.);
        let surface =
            || div().rounded(radius).bg(c.flyout).border_1().border_color(c.flyout_border).shadow_lg().occlude();
        let quick = QUICK.iter().enumerate().map(|(index, emoji)| {
            let message = message.clone();
            div()
                .id(("quick", index))
                .role(Role::Button)
                .aria_label(*emoji)
                .flex()
                .items_center()
                .justify_center()
                .size(px(42.))
                .rounded_full()
                .cursor_pointer()
                .text_emoji()
                .text_size(px(25.))
                .line_height(px(42.))
                .hover(|this| this.bg(c.subtle_hover).text_size(px(30.)))
                .active(|this| this.bg(c.subtle_pressed))
                .on_click(cx.listener(move |this, _, _, cx| this.react(&message, emoji, cx)))
                .child(*emoji)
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
                    .role(Role::Button)
                    .aria_label("More emoji")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(42.))
                    .rounded_full()
                    .cursor_pointer()
                    .text_color(c.text_secondary)
                    .hover(|this| this.bg(c.subtle_hover))
                    .on_click(cx.listener(|this, _, window, cx| this.show_all_emoji(window, cx)))
                    .child(Icon::Add.size(px(16.))),
            )
            .into_any_element();

        type Act = fn(&mut Conversation, &Message, &mut Window, &mut Context<Conversation>);
        let mut acts: Vec<(Icon, &str, bool, Act)> =
            vec![(Icon::Reply, "Answer", false, |this, message, window, cx| this.answer(message, window, cx))];
        if let Body::Text { text, files, .. } = &message.body {
            if !text.is_empty() {
                acts.push((Icon::Copy, "Copy", false, |this, message, _, cx| {
                    if let Body::Text { text, .. } = &message.body {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    }
                    this.close_popup(cx);
                }));
            }
            if !files.is_empty() {
                acts.push((Icon::Download, "Save", false, |this, message, _, cx| {
                    if let Body::Text { files, .. } = &message.body {
                        files.iter().for_each(|file| this.save(file, cx));
                    }
                    this.close_popup(cx);
                }));
            }
            if message.is_mine && !text.is_empty() {
                acts.push((Icon::Edit, "Change", false, |this, message, window, cx| this.edit(message, window, cx)));
            }
        }
        if message.is_mine {
            acts.push((Icon::Undo, "Take back", true, |this, message, _, cx| this.take_back(message, cx)));
        }
        let acts = acts.into_iter().map(|(icon, name, is_critical, act)| {
            let message = message.clone();
            div()
                .id(name)
                .role(Role::MenuItem)
                .aria_label(name)
                .flex()
                .items_center()
                .gap(px(12.))
                .h(px(38.))
                .px(px(13.))
                .rounded(px(14.))
                .cursor_pointer()
                .text_body(&style)
                .when(is_critical, |this| this.text_color(c.critical))
                .hover(|this| this.bg(c.subtle_hover))
                .active(|this| this.bg(c.subtle_pressed))
                .on_click(cx.listener(move |this, _, window, cx| act(this, &message, window, cx)))
                .child(icon.size(px(16.)))
                .child(name)
        });
        let menu = surface().w(px(196.)).p(px(5.)).flex().flex_col().children(acts.collect::<Vec<_>>());
        let content = div()
            .id("message-popup")
            .role(Role::Menu)
            .flex()
            .flex_col()
            .gap(px(7.))
            .when(message.is_mine, |this| this.items_end())
            .map(|this| match picker {
                Some(picker) => this.child(surface().p(px(14.)).child(picker.clone())),
                None => this.child(bar).when(!only_emoji, |this| this.child(menu)),
            })
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_popup(cx)))
            .rise(("popup", number(message.id)), 0);
        // One's own messages are at the right edge, so theirs opens to the left.
        let anchor = if message.is_mine { gpui_kit::Anchor::TopRight } else { gpui_kit::Anchor::TopLeft };
        let _ = window;
        let place = point(place.x, place.y + px(10.));
        Some(
            deferred(anchored().anchor(anchor).position(place).snap_to_window_with_margin(px(10.)).child(content))
                .with_priority(2)
                .into_any_element(),
        )
    }

    /// A picture as large as the window.
    fn viewer(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let file = self.viewing.clone()?;
        let size = window.viewport_size();
        let (width, height) = file.shape.unwrap_or((4, 3));
        let (width, height) = (width.max(1) as f32, height.max(1) as f32);
        let room = (size.width / px(1.) - 120., size.height / px(1.) - 150.);
        let scale = (room.0 / width).min(room.1 / height).min(1.5);
        let picture = photo::photo(self.id, &file, true, px(14.), &self.pictures, window, cx);
        let close = cx.listener(|this: &mut Self, _: &gpui_kit::ClickEvent, _, cx| {
            this.viewing = None;
            cx.notify();
        });
        let again = cx.listener(|this: &mut Self, _: &gpui_kit::ClickEvent, _, cx| {
            this.viewing = None;
            cx.notify();
        });
        let style = cx.style();
        let saved = file.clone();
        let content = div()
            .id("viewer")
            .occlude()
            .w(size.width)
            .h(size.height)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(18.))
            .bg(gpui_kit::black().opacity(0.86))
            .on_click(close)
            .child(
                div()
                    .id("viewed")
                    .relative()
                    .w(px(width * scale))
                    .h(px(height * scale))
                    .rounded(px(14.))
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(picture),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .text_body(&style)
                    .text_color(gpui_kit::white().opacity(0.75))
                    .child(file.name.clone())
                    .child(Button::new("save-viewed", "Save").icon(Icon::Download).on_click(cx.listener(
                        move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.save(&saved, cx);
                        },
                    )))
                    .child(Button::new("close-viewer", "Close").on_click(again)),
            );
        let content = content.rise_for(Duration::from_millis(160), 0., ("viewer", number(file.id)), 0);
        Some(deferred(anchored().position(Point::default()).child(content)).with_priority(3).into_any_element())
    }
}

/// A name that is not taken yet in this folder.
fn free_path(folder: &std::path::Path, name: &str) -> std::path::PathBuf {
    let name = &open::safe_name(name);
    let (stem, ending) = match name.rsplit_once('.') {
        Some((stem, ending)) => (stem, format!(".{ending}")),
        None => (name.as_str(), String::new()),
    };
    let names = (1..).map(|count| if count == 1 { name.clone() } else { format!("{stem} ({count}){ending}") });
    let mut paths = names.map(|name| folder.join(name));
    paths.find(|path| !path.exists()).unwrap_or_else(|| folder.join(name))
}

fn aside(words: SharedString, cx: &App) -> AnyElement {
    let style = cx.style();
    let words = div().text_caption(&style).text_color(style.colors.text_tertiary).text_center().child(words);
    div().w_full().flex().justify_center().child(words).into_any_element()
}

fn new_line(cx: &App) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let line = || div().flex_1().h(px(1.)).bg(c.waiting.opacity(0.5));
    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(12.))
        .child(line())
        .child(div().text_caption(&style).font_weight(FontWeight::SEMIBOLD).text_color(c.waiting_text).child("New"))
        .child(line())
        .into_any_element()
}

impl Render for Conversation {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        self.look(window, cx);
        self.born.retain(|_, since| since.elapsed() < Duration::from_secs(1));
        let this = cx.entity();
        let (popup, viewer) = (self.popup(window, cx), self.viewer(window, cx));
        let trouble = self.trouble.clone().map(|words| {
            div()
                .id("trouble")
                .w_full()
                .max_w(px(WIDTH))
                .pb(px(8.))
                .text_caption(&style)
                .text_color(c.critical)
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.trouble = None;
                    cx.notify();
                }))
                .child(words)
        });
        let bottom = match self.is_gone() {
            true => div()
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
                        .child("You are not in this chat any more. You can still look back."),
                )
                .into_any_element(),
            false => self.composer.clone().into_any_element(),
        };
        let (glow, line) = (c.selected, c.selected_border);
        div()
            .id("conversation")
            .size_full()
            .flex()
            .flex_col()
            .rounded(style.metrics.card_radius)
            .drag_over::<ExternalPaths>(move |this, _, _, _| this.bg(glow).border_1().border_color(line))
            .drag_over::<DraggedFiles>(move |this, _, _, _| this.bg(glow).border_1().border_color(line))
            .on_drop(cx.listener(|this, files: &DraggedFiles, window, cx| this.take_in(files, window, cx)))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                let files = paths.paths().iter().filter(|path| path.is_file()).cloned().map(Source::File).collect();
                this.composer.update(cx, |composer, cx| composer.add(files, window, cx));
            }))
            .child(
                div().flex_1().min_h_0().w_full().child(
                    MessageScroller::new("messages", self.scroller.clone(), move |index, window, cx| {
                        this.update(cx, |this, cx| this.row(index, window, cx))
                    })
                    .with_row_style(StyleRefinement::default().pb(px(0.)).px(px(0.)))
                    .with_jump_button_label("Go to the newest")
                    .with_jump_button_style(hub_chat_ui::look::jump(&style))
                    .size_full(),
                ),
            )
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .px(px(24.))
                    .pb(px(16.))
                    .children(trouble)
                    .child(div().w_full().max_w(px(WIDTH)).child(bottom)),
            )
            .children(popup)
            .children(viewer)
    }
}
