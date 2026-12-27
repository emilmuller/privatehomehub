//! A chat from top to bottom: what was said in one conversation, what the AI told somebody about it by itself, and the
//! days in between.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher as _},
    ops::Range,
    rc::Rc,
};

use gpui_kit::base::motion::transition;
use gpui_kit::component::message_scroller::{MessageScroller, MessageScrollerState};
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, ElementId, Entity, EntityId, FontWeight, Pixels, SharedString, StyleRefinement, Subscription,
    Window, div, px,
};
use hub_app::{HomeAssistant, words::day_name};
use hub_client::protocol::ai::Notification;
use hub_elements_ui::{ready, with_figures};
use hub_tasks::Instant;
use hub_ui::{
    ActiveStyle, AssistantLight, MessageKeys, Notice, StyledText, Tone, floats_below, high, messages,
    motion::{Moves as _, USUAL},
    only_said, smooth,
};
use hub_views::conversation::{Row, listening};
use jiff::{Timestamp, ZonedDateTime, civil::Date, tz::TimeZone};
use uuid::Uuid;

use crate::{
    bubble::{self, Side},
    composer::WIDEST,
    days::between,
    look,
    motion::{Held, is_new},
    signs::mood,
    transcript::{self, Moved, Shape, Transcript, under},
};

pub struct Timeline {
    transcript: Entity<Transcript>,
    /// The light in the icon of the assistant at the end. `None` if the icon stands somewhere else in the window.
    light: Option<AssistantLight>,
    /// How many letters somebody has written in the field below, and not sent.
    written: usize,
    /// What the AI said about it by itself, with its text once it was in view.
    notes: Vec<Note>,
    items: Vec<Item>,
    scroller: Entity<MessageScrollerState>,
    keys: MessageKeys,
    /// What was read aloud already, or was there before.
    heard: HashSet<u64>,
    /// What came just now, for those who can't see it.
    unread_aloud: Vec<String>,
    held: Held,
    /// When something came that isn't a row, which know that themselves.
    born: HashMap<Item, Instant>,
    /// How high the items are that were drawn.
    heights: Rc<RefCell<HashMap<Item, Pixels>>>,
    _moves: Subscription,
}

struct Note {
    news: Notification,
    text: Option<Entity<TextViewState>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Item {
    Day(Date),
    Row(usize),
    Note(Uuid),
    /// The icon of the assistant, which stays at the end of the chat and shows what it does.
    Icon,
}

/// Who somebody hears from in an item.
#[derive(Clone, Copy, PartialEq)]
enum From {
    Person,
    Ai,
    /// What the AI does, between its words.
    Work,
    /// When it was, under the last of its words.
    Foot,
    Nobody,
}

/// How large the icon of the assistant is.
const ICON: Pixels = px(30.);

impl Timeline {
    pub fn of(
        transcript: Entity<Transcript>,
        notes: Vec<Notification>,
        light: Option<AssistantLight>,
        cx: &mut Context<Self>,
    ) -> Self {
        let moves = cx.subscribe(&transcript, |this, _, moved, cx| this.follow(moved, cx));
        let mut this = Self {
            transcript,
            light,
            written: 0,
            notes: Vec::new(),
            items: Vec::new(),
            scroller: cx.new(|cx| MessageScrollerState::new(0, cx)),
            keys: MessageKeys::new(cx),
            heard: HashSet::new(),
            unread_aloud: Vec::new(),
            held: Held::default(),
            born: HashMap::new(),
            heights: Rc::default(),
            _moves: moves,
        };
        this.set_notes(notes, cx);
        this.know_rows(cx);
        this
    }

    /// How high all of it is together, as far as it was drawn. That is enough for a window that is as high as a short chat.
    pub fn height(&self) -> Option<Pixels> {
        let heights = self.heights.borrow();
        let known = self.items.iter().filter_map(|item| heights.get(item)).copied();
        known.reduce(|sum, height| sum + height)
    }

    /// The assistant listens while somebody writes to it.
    pub fn hear(&mut self, written: usize, cx: &mut Context<Self>) {
        if self.written != written {
            self.written = written;
            cx.notify();
        }
    }

    /// The keyboard goes to the messages, and begins with the newest.
    pub fn focus_messages(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.keys.begin(window, cx);
    }

    pub fn set_notes(&mut self, notes: Vec<Notification>, cx: &mut Context<Self>) {
        let mut known = std::mem::take(&mut self.notes);
        self.notes = notes
            .into_iter()
            .map(|news| match known.iter().position(|note| note.news.id == news.id) {
                Some(place) => Note { news, ..known.swap_remove(place) },
                None => Note { news, text: None },
            })
            .collect();
        self.arrange(cx);
        cx.notify();
    }

    fn follow(&mut self, moved: &Moved, cx: &mut Context<Self>) {
        match moved {
            Moved::Loaded => {
                self.arrange(cx);
                self.know_rows(cx);
            }
            Moved::Rows(changed) => {
                self.hear_rows(changed.clone(), cx);
                self.arrange(cx);
                self.measure_rows(changed.clone(), cx);
            }
            Moved::Found(row) => {
                if let Some(place) = self.items.iter().position(|item| *item == Item::Row(*row)) {
                    self.scroller.update(cx, |scroller, cx| scroller.scroll_to_item(place, cx));
                }
            }
            Moved::End => {
                self.held = Held::default();
                self.scroller.update(cx, |scroller, cx| scroller.scroll_to_end(cx));
            }
            Moved::Hold => self.held.begin(&self.scroller, cx),
            Moved::Ticked => {}
        }
        cx.notify();
    }

    /// All that is there when somebody opens it is nothing new, except that the AI is at work.
    fn know_rows(&mut self, cx: &mut Context<Self>) {
        self.hear_rows(0..usize::MAX, cx);
        self.unread_aloud.clear();
        let last = self.transcript.read(cx).rows().last();
        self.unread_aloud.extend(last.filter(|row| **row == Row::Beginning).and_then(Row::read_aloud));
    }

    /// Finds out what in these rows is new to somebody who can't see them.
    fn hear_rows(&mut self, rows: Range<usize>, cx: &mut Context<Self>) {
        let transcript = self.transcript.read(cx);
        for (place, row) in transcript.rows().iter().enumerate().take(rows.end).skip(rows.start) {
            let Some(words) = row.read_aloud() else { continue };
            // An answer and a question can move when the steps above them fold up.
            let which = match row {
                Row::Answer { .. } => hash_of(&(row.is_like(), &words)),
                Row::Wait(call) => hash_of(&call.id),
                _ => hash_of(&(row.is_like(), place)),
            };
            if self.heard.insert(which) {
                self.unread_aloud.push(words);
            }
        }
    }

    /// Has a screen reader say what came. In the background, the notifications of the system do that.
    fn read_aloud(&mut self, window: &mut Window) {
        for words in std::mem::take(&mut self.unread_aloud) {
            if window.is_window_active() {
                window.announce(words);
            }
        }
    }

    /// The list measures an item once, so it has to hear when one has another height.
    fn measure_rows(&self, rows: Range<usize>, cx: &mut Context<Self>) {
        let has_changed = |item: &Item| matches!(item, Item::Row(row) if rows.contains(row));
        for (place, _) in self.items.iter().enumerate().filter(|(_, item)| has_changed(item)) {
            self.scroller.update(cx, |scroller, cx| scroller.remeasure_items(place..place + 1, cx));
        }
    }

    /// Puts everything in the order of time and only touches what moved.
    fn arrange(&mut self, cx: &mut Context<Self>) {
        let items = self.all_items(cx);
        let same = |(a, b): &(&Item, &Item)| a == b;
        let start = items.iter().zip(&self.items).take_while(same).count();
        let rest = items.len().min(self.items.len()) - start;
        let end = items.iter().rev().zip(self.items.iter().rev()).take(rest).take_while(same).count();
        let (old, new) = (self.items.len() - end, items.len() - end);
        if !self.items.is_empty() {
            self.born.retain(|_, born| is_new(Some(*born)));
            let came = items[start..new].iter().filter(|item| !self.items.contains(item));
            self.born.extend(came.map(|item| (*item, Instant::now())));
        }
        self.items = items;
        if start < old || start < new {
            self.scroller.update(cx, |scroller, cx| scroller.splice(start..old, new - start, cx));
        }
    }

    fn all_items(&self, cx: &Context<Self>) -> Vec<Item> {
        let transcript = self.transcript.read(cx);
        // The icon says that it begins.
        let is_shown =
            |row: usize| !(self.light.is_some() && matches!(transcript.rows().get(row), Some(Row::Beginning)));
        let rows = transcript.dates().iter().enumerate().filter(|(row, _)| is_shown(*row));
        let mut all: Vec<(Timestamp, Item)> = rows.map(|(row, at)| (*at, Item::Row(row))).collect();
        all.extend(self.notes.iter().map(|note| (note.news.created_at, Item::Note(note.news.id))));
        all.sort_by_key(|(at, _)| *at);

        let zone = TimeZone::system();
        let date = |at: Timestamp| at.to_zoned_datetime(zone.clone()).date();
        // Nobody has to hear that something is from today, as long as nothing in it is older.
        let mut day = Some(date(Timestamp::now()));
        let mut items = Vec::with_capacity(all.len() + 4);
        for (at, item) in all {
            // What is being written has no time yet.
            if at < Timestamp::MAX && day != Some(date(at)) {
                day = Some(date(at));
                items.push(Item::Day(date(at)));
            }
            items.push(item);
        }
        if self.light.is_some() && !items.is_empty() {
            items.push(Item::Icon);
        }
        items
    }

    fn from(&self, item: &Item, cx: &Context<Self>) -> From {
        match item {
            Item::Row(row) => match self.transcript.read(cx).rows().get(*row) {
                Some(Row::Person(_)) => From::Person,
                Some(Row::Answer { .. }) => From::Ai,
                Some(Row::Foot { .. }) => From::Foot,
                _ => From::Work,
            },
            Item::Note(_) => From::Ai,
            Item::Day(_) | Item::Icon => From::Nobody,
        }
    }

    /// Stands for an item on the keyboard. The icon only says something while there is nothing else.
    fn number_of(&self, item: &Item, cx: &Context<Self>) -> Option<u64> {
        let says_something = *item != Item::Icon || self.transcript.read(cx).rows().contains(&Row::Beginning);
        says_something.then(|| hash_of(item))
    }

    fn item(&mut self, place: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(item) = self.items.get(place).copied() else { return div().into_any_element() };
        let from = self.from(&item, cx);
        let before = place.checked_sub(1).and_then(|before| self.items.get(before)).map(|item| self.from(item, cx));
        let after = self.items.get(place + 1).map(|item| self.from(item, cx));
        let closes = after != Some(from);
        let ends = closes && !(from == From::Ai && matches!(after, Some(From::Work | From::Foot)));
        let is_past = self.items[place + 1..].iter().any(|item| self.from(item, cx) == From::Person);
        let shape = Shape { opens: before != Some(from), closes, ends, is_past };
        let gap = match (&item, from, before) {
            (Item::Day(_), ..) => 22.,
            (Item::Icon, ..) => 10.,
            (_, _, None) => 12.,
            (_, _, Some(From::Nobody)) => 8.,
            (_, From::Foot, _) => 2.,
            (_, From::Person | From::Ai, Some(before)) if before == from => 3.,
            (_, From::Work, _) | (_, _, Some(From::Work)) => 8.,
            _ => 14.,
        };
        let is_last = place + 1 == self.items.len();
        let rows = self.transcript.read(cx).rows();
        let waits = matches!(item, Item::Row(row) if matches!(rows.get(row), Some(Row::Wait(_))));
        let content = match item {
            Item::Row(row) => {
                self.transcript.update(cx, |transcript, cx| transcript.row(row, shape, window, cx)).into_any_element()
            }
            Item::Day(day) => between(day_name(day, ZonedDateTime::now().date()).into(), cx),
            Item::Note(id) => self.note(id, shape, cx),
            Item::Icon => self.icon(window, cx),
        };
        let writer = match from {
            From::Person => Some("You:"),
            From::Ai => Some("Assistant:"),
            From::Work | From::Foot | From::Nobody => None,
        };
        let content = div().w_full().children(writer.map(only_said)).child(content);
        let content = match self.number_of(&item, cx) {
            Some(number) if waits => self.keys.row_to_answer(number, content).into_any_element(),
            Some(number) => self.keys.row(number, content).into_any_element(),
            None => content.into_any_element(),
        };
        let row = div()
            .w_full()
            .flex()
            .justify_center()
            .px(px(24.))
            .pt(px(gap))
            .when(is_last, |this| this.pb(px(18.)))
            .child(div().w_full().max_w(px(WIDEST)).child(content));
        let (this, heights) = (cx.weak_entity(), self.heights.clone());
        let is_new = match item {
            Item::Row(row) => self.transcript.read(cx).is_new(row),
            _ => is_new(self.born.get(&item).copied()),
        };
        let line = div()
            .w_full()
            .on_children_prepainted(move |rows, _, cx| {
                let Some(height) = rows.first().map(|row| row.size.height) else { return };
                if heights.borrow_mut().insert(item, height) != Some(height) {
                    let this = this.clone();
                    cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
                }
            })
            .child(row);
        let id = ElementId::from(SharedString::from(format!("{item:?}")));
        smooth(id).as_list().opens(is_new).child(line).into_any_element()
    }

    /// What its icon is called, for the light in it. Each chat has one of its own.
    pub fn icon_of(timeline: EntityId) -> ElementId {
        ("icon-of-chat", timeline).into()
    }

    /// It listens, thinks, speaks and rests in one and the same place, so it goes from one to the other.
    fn icon(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let transcript = self.transcript.read(cx);
        let begins = transcript.rows().contains(&Row::Beginning);
        let light = self.light.as_ref();
        let (mood, letters) = mood(listening(transcript.doing(), self.written));
        let words = transition("begins", if begins { 1.0_f32 } else { 0. }, USUAL.transition(), window, cx);
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .h(high(34.))
            .ml(px(-2.))
            .children(light.map(|light| {
                HomeAssistant::face(Self::icon_of(cx.entity_id()), ICON, cx).of(light).mood(mood).letters(letters)
            }))
            .when(words > 0., |this| this.child(transcript::begins(cx).opacity(words)))
            .into_any_element()
    }

    /// Something the AI said without being asked.
    fn note(&mut self, id: Uuid, shape: Shape, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let Some(note) = self.notes.iter_mut().find(|note| note.news.id == id) else { return div().into_any_element() };
        let news = &note.news;
        let text =
            note.text.get_or_insert_with(|| cx.new(|cx| TextViewState::markdown(&ready(&news.text), cx))).clone();
        let title = news.title.clone();
        let time = transcript::clock(news.created_at);
        let words =
            with_figures(TextView::new(&text)).selectable(true).style(look::markdown(&style, cx)).text_reading(&style);
        div()
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .child(
                div()
                    .relative()
                    .min_w_0()
                    .max_w(bubble::widest(&style))
                    .child(bubble::background(Side::Ai, bubble::corners(Side::Ai, shape.opens, shape.closes), cx))
                    .child(
                        div()
                            .relative()
                            .px(bubble::BESIDE)
                            .py(px(11.))
                            .child(div().pb(px(3.)).text_reading(&style).font_weight(FontWeight::SEMIBOLD).child(title))
                            .child(words),
                    ),
            )
            .child(under(time, cx))
            .into_any_element()
    }
}

fn hash_of(it: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    it.hash(&mut hasher);
    hasher.finish()
}

impl Render for Timeline {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        if self.items.is_empty() && self.transcript.read(cx).talk().ready().is_none() {
            let waiting = self.transcript.read(cx).talk().show(cx, |_| div().into_any_element());
            return div().size_full().flex().flex_col().items_center().pt(px(40.)).px(px(28.)).child(waiting);
        }
        // This cannot be done while the list draws its rows.
        if let Some(row) = self.transcript.update(cx, |transcript, _| transcript.folding()) {
            self.measure_rows(row..row + 1, cx);
            window.request_animation_frame();
        }
        self.held.keep(&self.scroller, window, cx);
        self.read_aloud(window);
        let trouble = self.transcript.read(cx).trouble();
        let this = cx.entity();
        let shown = MessageScroller::new("talk", self.scroller.clone(), move |place, window, cx| {
            this.update(cx, |this, cx| this.item(place, window, cx))
        })
        .with_row_style(StyleRefinement::default().pb(px(0.)).px(px(0.)))
        .with_jump_button_label("Jump to latest");
        let trouble = trouble.map(|words| {
            div().w_full().flex().justify_center().px(px(24.)).pb(px(12.)).child(
                div()
                    .w_full()
                    .max_w(px(WIDEST))
                    .text_color(style.colors.critical)
                    .child(Notice::new(Tone::Critical, "Something went wrong").text(words)),
            )
        });
        let shown = messages("all", &self.scroller, shown, look::jump(&style));
        let rows = self.items.iter().map(|item| self.number_of(item, cx));
        let shown = self.keys.around(rows, &self.scroller, shown, |_, _, _, _| false, window, cx);
        div().size_full().child(floats_below(shown, div().w_full().children(trouble)))
    }
}
