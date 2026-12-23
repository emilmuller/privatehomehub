//! Everything that was said to the AI and by it, in the order of time: one chat, made of as many conversations as there
//! were topics. A single topic is the same with only that one in it.

use std::ops::Range;

use gpui_kit::base::motion::transition;
use gpui_kit::component::message_scroller::{MessageScroller, MessageScrollerState};
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, FontWeight, Role, SharedString, StyleRefinement, Subscription,
    Window, div, px,
};
use hub_app::Loaded;
use hub_client::protocol::ai::{Content, ConversationKind, Notification};
use hub_elements_ui::{ready, with_figures};
use hub_ui::{ActiveStyle, Icon, Light, Link, Notice, StyledText, Tone, progress_ring};
use jiff::{Timestamp, ZonedDateTime, civil::Date, tz::TimeZone};
use uuid::Uuid;

use crate::{
    bubble::{self, Side, WIDTH},
    days::{between, day_name},
    look,
    motion::smooth,
    news::beginning,
    talk::{Row, Said, said},
    transcript::{self, Moved, Shape, Transcript, said_bubble, under},
    written::Writings,
};

pub struct Timeline {
    /// Whether all topics are in it, or only one.
    is_whole: bool,
    /// Another view is in front of this one, so it stays where it is.
    pub is_resting: bool,
    transcripts: Vec<(Entity<Transcript>, Subscription)>,
    /// What the AI found out by itself, newest first, with its text once it was in view.
    notes: Vec<Note>,
    /// Said here, and not yet in one of the topics.
    pending: Vec<Pending>,
    writings: Writings,
    said: u64,
    /// There are topics that are not loaded, and everything before this could have gaps.
    gaps_before: Option<Timestamp>,
    items: Vec<Item>,
    scroller: Entity<MessageScrollerState>,
}

struct Note {
    news: Notification,
    text: Option<Entity<TextViewState>>,
}

struct Pending {
    number: u64,
    content: Vec<Content>,
    said: Said,
    /// How often somebody said exactly this before.
    before: usize,
    /// Why it did not get to the hub.
    trouble: Option<SharedString>,
}

#[derive(Clone, PartialEq)]
enum Item {
    /// There is more, and it is on its way.
    Earlier,
    Day(Date),
    /// What the next words are about.
    Topic(Uuid, SharedString),
    Row(Entity<Transcript>, usize),
    Note(Uuid),
    Pending(u64),
}

/// What somebody wants, and only the page can do.
pub enum Wish {
    /// See only this topic.
    Topic(Uuid),
    /// See more of what was before.
    Earlier,
    /// Say what did not get to the hub once more.
    Again(Vec<Content>),
}

impl EventEmitter<Wish> for Timeline {}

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

impl Timeline {
    /// Only one topic.
    pub fn of(transcript: Entity<Transcript>, cx: &mut Context<Self>) -> Self {
        let mut this = Self::new(false, cx);
        this.add(transcript, cx);
        this.arrange(cx);
        this
    }

    /// All of them. [`Self::show`] says which there are.
    pub fn whole(cx: &mut Context<Self>) -> Self {
        Self::new(true, cx)
    }

    fn new(is_whole: bool, cx: &mut Context<Self>) -> Self {
        Self {
            is_whole,
            is_resting: false,
            transcripts: Vec::new(),
            notes: Vec::new(),
            pending: Vec::new(),
            writings: Writings::default(),
            said: 0,
            gaps_before: None,
            items: Vec::new(),
            scroller: cx.new(|cx| MessageScrollerState::new(0, cx)),
        }
    }

    fn add(&mut self, transcript: Entity<Transcript>, cx: &mut Context<Self>) {
        let moves = cx.subscribe(&transcript, |this, transcript, moved, cx| this.follow(&transcript, moved, cx));
        self.transcripts.push((transcript, moves));
    }

    /// Everything that is loaded or on its way. `gaps_before` is when the newest of the others was last talked about.
    pub fn show(
        &mut self,
        transcripts: Vec<Entity<Transcript>>,
        notes: Vec<Notification>,
        gaps_before: Option<Timestamp>,
        cx: &mut Context<Self>,
    ) {
        self.transcripts.retain(|(known, _)| transcripts.contains(known));
        for transcript in transcripts {
            if self.transcripts.iter().all(|(known, _)| *known != transcript) {
                self.add(transcript, cx);
            }
        }
        let mut known = std::mem::take(&mut self.notes);
        self.notes = notes
            .into_iter()
            .map(|news| match known.iter().position(|note| note.news.id == news.id) {
                Some(place) => known.swap_remove(place),
                None => Note { news, text: None },
            })
            .collect();
        self.gaps_before = gaps_before;
        self.arrange(cx);
        cx.notify();
    }

    /// Shows words at once. They stay until the topic that the hub finds for them has them.
    pub fn say(&mut self, content: Vec<Content>, cx: &mut Context<Self>) -> u64 {
        self.said += 1;
        let said = Said { is_sending: true, ..said(&content, None) };
        let before = self.times_said(&said, cx) + self.pending.iter().filter(|one| one.said == said).count();
        self.pending.push(Pending { number: self.said, content, said, before, trouble: None });
        self.arrange(cx);
        self.scroller.update(cx, |scroller, cx| scroller.scroll_to_end(cx));
        cx.notify();
        self.said
    }

    /// What came of it: nothing more to show, or why it did not work.
    pub fn done(&mut self, number: u64, trouble: Option<SharedString>, cx: &mut Context<Self>) {
        match trouble {
            None => self.pending.retain(|one| one.number != number),
            Some(words) => {
                if let Some(one) = self.pending.iter_mut().find(|one| one.number == number) {
                    one.trouble = Some(words);
                }
                self.measure(|item| *item == Item::Pending(number), cx);
            }
        }
        self.arrange(cx);
        cx.notify();
    }

    fn times_said(&self, said: &Said, cx: &Context<Self>) -> usize {
        let is_it =
            |row: &&Row| matches!(row, Row::Person(other) if other.text == said.text && other.images == said.images);
        self.transcripts.iter().map(|(transcript, _)| transcript.read(cx).rows().iter().filter(is_it).count()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The last thing somebody said, and when, for the list of chats.
    pub fn last_words(&self, cx: &App) -> Option<(SharedString, Timestamp)> {
        let you = |said: &Said| match said.text.trim() {
            "" => "You: Picture".into(),
            text => format!("You: {}", beginning(text)).into(),
        };
        if let Some(last) = self.pending.last() {
            return Some((you(&last.said), Timestamp::now()));
        }
        self.items.iter().rev().find_map(|item| match item {
            Item::Row(transcript, row) => {
                let transcript = transcript.read(cx);
                let words = match transcript.rows().get(*row)? {
                    Row::Person(said) => you(said),
                    Row::Answer { text, .. } => beginning(text),
                    _ => return None,
                };
                // What is being written right now has no time yet.
                let at = transcript.dates().get(*row).copied().filter(|at| *at < Timestamp::MAX);
                Some((words, at.unwrap_or_else(Timestamp::now)))
            }
            Item::Note(id) => {
                let news = &self.notes.iter().find(|note| note.news.id == *id)?.news;
                Some((beginning(&news.text), news.created_at))
            }
            _ => None,
        })
    }

    /// Whether somebody reads what was said earlier, and does not see what is new.
    pub fn is_scrolled_up(&self, cx: &Context<impl Sized>) -> bool {
        self.scroller.read(cx).is_scrolled_up()
    }

    fn follow(&mut self, transcript: &Entity<Transcript>, moved: &Moved, cx: &mut Context<Self>) {
        match moved {
            Moved::Loaded => self.arrange(cx),
            Moved::Rows(changed) => {
                self.arrange(cx);
                self.measure_rows(transcript, changed.clone(), cx);
            }
            Moved::Found(_) | Moved::End | Moved::Hold if self.is_resting => return,
            Moved::Found(row) => {
                let found = self.items.iter().position(|item| *item == Item::Row(transcript.clone(), *row));
                if let Some(place) = found {
                    self.scroller.update(cx, |scroller, cx| scroller.scroll_to_item(place, cx));
                }
            }
            Moved::End => self.scroller.update(cx, |scroller, cx| scroller.scroll_to_end(cx)),
            Moved::Hold => self.scroller.update(cx, |scroller, cx| {
                scroller.scroll_to_offset(scroller.logical_scroll_top(), cx);
            }),
        }
        cx.notify();
    }

    /// The list measures an item once, so it has to hear when one has another height.
    fn measure(&self, has_changed: impl Fn(&Item) -> bool, cx: &mut Context<Self>) {
        for (place, _) in self.items.iter().enumerate().filter(|(_, item)| has_changed(item)) {
            self.scroller.update(cx, |scroller, cx| scroller.remeasure_items(place..place + 1, cx));
        }
    }

    fn measure_rows(&self, transcript: &Entity<Transcript>, rows: Range<usize>, cx: &mut Context<Self>) {
        self.measure(|item| matches!(item, Item::Row(of, row) if of == transcript && rows.contains(row)), cx);
    }

    /// Puts everything in the order of time and only touches what moved.
    pub fn arrange(&mut self, cx: &mut Context<Self>) {
        let is_loading =
            |(transcript, _): &(Entity<Transcript>, _)| matches!(transcript.read(cx).talk(), Loaded::Loading);
        // Otherwise the first ones would jump around until the last one is there.
        if self.is_whole && self.items.is_empty() && self.transcripts.iter().any(is_loading) {
            return;
        }
        let items = if self.is_whole { self.all_items(cx) } else { self.rows_of_one(cx) };
        let same = |(a, b): &(&Item, &Item)| a == b;
        let start = items.iter().zip(&self.items).take_while(same).count();
        let rest = items.len().min(self.items.len()) - start;
        let end = items.iter().rev().zip(self.items.iter().rev()).take(rest).take_while(same).count();
        let (old, new) = (self.items.len() - end, items.len() - end);
        self.items = items;
        if start < old || start < new {
            self.scroller.update(cx, |scroller, cx| scroller.splice(start..old, new - start, cx));
        }
    }

    fn rows_of_one(&self, cx: &Context<Self>) -> Vec<Item> {
        let rows = |(transcript, _): &(Entity<Transcript>, _)| {
            (0..transcript.read(cx).rows().len()).map(|row| Item::Row(transcript.clone(), row)).collect::<Vec<_>>()
        };
        self.transcripts.iter().flat_map(rows).collect()
    }

    fn all_items(&mut self, cx: &Context<Self>) -> Vec<Item> {
        let mut pending = std::mem::take(&mut self.pending);
        pending.retain(|one| self.times_said(&one.said, cx) <= one.before);
        self.pending = pending;

        // When it was, what it is, and which topic it belongs to.
        let mut all: Vec<(Timestamp, Item, Option<Uuid>)> = Vec::new();
        for (transcript, _) in &self.transcripts {
            let one = transcript.read(cx);
            // What the AI does by itself is only of interest once it says something about it, or somebody answers.
            let mut is_shown = one.conversation().is_none_or(|about| about.kind == ConversationKind::Chat);
            let is_chat = is_shown;
            for (index, (row, at)) in one.rows().iter().zip(one.dates()).enumerate() {
                match row {
                    Row::Person(_) => is_shown = true,
                    Row::Notice(_) if !is_chat => is_shown = false,
                    // How much the AI remembers is not something people have to think about here.
                    Row::Shortened => continue,
                    _ => {}
                }
                if is_shown || matches!(row, Row::Wait(_)) {
                    all.push((*at, Item::Row(transcript.clone(), index), one.id));
                }
            }
        }
        for news in self.notes.iter().map(|note| &note.news) {
            let topic = news.conversation.filter(|about| self.is_topic(*about, cx));
            all.push((news.created_at, Item::Note(news.id), topic));
        }
        if let Some(since) = self.gaps_before {
            all.retain(|(at, ..)| *at >= since);
        }
        all.sort_by_key(|(at, ..)| *at);

        let title = |topic: Uuid| {
            let of =
                self.transcripts.iter().map(|(transcript, _)| transcript.read(cx)).find(|one| one.id == Some(topic));
            of.and_then(Transcript::conversation).map(|about| about.title.trim().to_owned()).filter(|t| !t.is_empty())
        };
        let zone = TimeZone::system();
        let (mut day, mut topic) = (None, None);
        let mut items = Vec::with_capacity(all.len() + 8);
        if self.gaps_before.is_some() {
            items.push(Item::Earlier);
        }
        for (at, item, about) in all {
            // What is being written has no time yet.
            let date = (at < Timestamp::MAX).then(|| at.to_zoned_datetime(zone.clone()).date());
            if let Some(date) = date.filter(|date| day != Some(*date)) {
                day = Some(date);
                items.push(Item::Day(date));
            }
            if about != topic {
                topic = about;
                items.extend(about.and_then(|about| Some(Item::Topic(about, title(about)?.into()))));
            }
            items.push(item);
        }
        items.extend(self.pending.iter().map(|one| Item::Pending(one.number)));
        items
    }

    /// Whether this is something people talk about, and not only work that the AI does by itself.
    fn is_topic(&self, id: Uuid, cx: &Context<Self>) -> bool {
        let mut all = self.transcripts.iter().filter_map(|(transcript, _)| transcript.read(cx).conversation());
        all.any(|about| about.id == id && about.kind == ConversationKind::Chat)
    }

    fn from(&self, item: &Item, cx: &Context<Self>) -> From {
        match item {
            Item::Row(transcript, row) => match transcript.read(cx).rows().get(*row) {
                Some(Row::Person(_)) => From::Person,
                Some(Row::Answer { .. }) => From::Ai,
                Some(Row::Foot { .. }) => From::Foot,
                _ => From::Work,
            },
            Item::Note(_) => From::Ai,
            Item::Pending(_) => From::Person,
            _ => From::Nobody,
        }
    }

    fn item(&mut self, place: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(item) = self.items.get(place).cloned() else { return div().into_any_element() };
        let from = self.from(&item, cx);
        let before = place.checked_sub(1).and_then(|before| self.items.get(before)).map(|item| self.from(item, cx));
        let after = self.items.get(place + 1).map(|item| self.from(item, cx));
        let closes = after != Some(from);
        let ends = closes && !(from == From::Ai && matches!(after, Some(From::Work | From::Foot)));
        let is_past = self.items[place + 1..].iter().any(|item| self.from(item, cx) == From::Person);
        let shape = Shape { opens: before != Some(from), closes, ends, is_past };
        let gap = match (&item, from, before) {
            (Item::Day(_), ..) => 22.,
            (Item::Topic(..), _, Some(From::Nobody)) => 10.,
            (Item::Topic(..), ..) => 24.,
            (_, _, None) => 12.,
            (_, _, Some(From::Nobody)) => 8.,
            (_, From::Foot, _) => 2.,
            (_, From::Person | From::Ai, Some(before)) if before == from => 3.,
            (_, From::Work, _) | (_, _, Some(From::Work)) => 8.,
            _ => 14.,
        };
        let is_last = place + 1 == self.items.len();
        let content = match item {
            Item::Row(transcript, row) => {
                // Rows only know their place in their own topic.
                let topic = ("topic", transcript.entity_id());
                let content = window.with_id(topic, |window| {
                    transcript.update(cx, |transcript, cx| transcript.row(row, shape, window, cx))
                });
                div().id(topic).child(content).into_any_element()
            }
            Item::Earlier => {
                cx.emit(Wish::Earlier);
                div().flex().justify_center().py(px(8.)).child(progress_ring("earlier", px(18.), cx)).into_any_element()
            }
            Item::Day(day) => between(day_name(day, ZonedDateTime::now().date()).into(), cx),
            Item::Topic(topic, title) => self.topic(place, topic, title, cx),
            Item::Note(id) => self.note(id, shape, cx),
            Item::Pending(number) => self.waiting(number, shape, is_last, cx),
        };
        div()
            .w_full()
            .flex()
            .justify_center()
            .px(px(24.))
            .pt(px(gap))
            .when(is_last, |this| this.pb(px(18.)))
            .child(div().w_full().max_w(px(WIDTH)).child(content))
            .into_any_element()
    }

    /// Says quietly what the words under it are about, and leads there.
    fn topic(&self, place: usize, topic: Uuid, title: SharedString, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        div()
            .w_full()
            .flex()
            .justify_center()
            .child(
                div()
                    .id(("about", place))
                    .role(Role::Link)
                    .aria_label(format!("Show only {title}"))
                    .tooltip(|window, cx| Tooltip::new("Show only this topic").build(window, cx))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .max_w(px(420.))
                    .px(px(8.))
                    .py(px(2.))
                    .rounded_full()
                    .cursor_pointer()
                    .text_caption(&style)
                    .text_color(c.text_tertiary)
                    .hover(|this| this.bg(c.subtle_hover).text_color(c.text_secondary))
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Wish::Topic(topic))))
                    .child(div().min_w_0().truncate().child(title))
                    .child(Icon::ChevronRight.size(px(11.))),
            )
            .into_any_element()
    }

    /// Something the AI said without being asked.
    fn note(&mut self, id: Uuid, shape: Shape, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = style.colors.clone();
        let is_topic = |about: &Uuid| self.is_topic(*about, cx);
        let of = self.notes.iter().find(|note| note.news.id == id).and_then(|note| note.news.conversation);
        // The way there is only of use when it is somewhere else.
        let work = of.filter(|about| !is_topic(about));
        let Some(note) = self.notes.iter_mut().find(|note| note.news.id == id) else { return div().into_any_element() };
        let news = &note.news;
        let text =
            note.text.get_or_insert_with(|| cx.new(|cx| TextViewState::markdown(&ready(&news.text), cx))).clone();
        let title = news.title.clone();
        let time = transcript::clock(news.created_at);
        let words = with_figures(TextView::new(&text))
            .selectable(true)
            .style(look::markdown(&style, cx))
            .text_size(look::text_size(&style))
            .line_height(look::line_height(&style))
            .text_color(c.text);
        div()
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .child(
                div()
                    .relative()
                    .min_w_0()
                    .max_w(px(transcript::WIDTH))
                    .child(bubble::background(Side::Ai, bubble::corners(Side::Ai, shape.opens, shape.closes), 0., cx))
                    .child(
                        div()
                            .relative()
                            .px(px(16.))
                            .py(px(11.))
                            .child(
                                div()
                                    .pb(px(3.))
                                    .text_size(look::text_size(&style))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .child(words),
                    ),
            )
            .child(under(
                div().flex().gap(px(8.)).child(time).children(work.map(|topic| {
                    let show = cx.listener(move |_, _: &gpui_kit::ClickEvent, _, cx| cx.emit(Wish::Topic(topic)));
                    Link::new(("how", id.as_u64_pair().1), "How it found this", show)
                })),
                cx,
            ))
            .into_any_element()
    }

    /// Words on their way, and a sign that the AI has begun.
    fn waiting(&mut self, number: u64, shape: Shape, is_last: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some(one) = self.pending.iter().find(|one| one.number == number) else { return div().into_any_element() };
        let style = cx.style();
        let c = &style.colors;
        let trouble = one.trouble.clone().map(|words| {
            let deal = |again: bool| {
                cx.listener(move |this: &mut Self, _: &gpui_kit::ClickEvent, _, cx| {
                    let Some(at) = this.pending.iter().position(|one| one.number == number) else { return };
                    let one = this.pending.remove(at);
                    this.arrange(cx);
                    cx.notify();
                    if again {
                        cx.emit(Wish::Again(one.content));
                    }
                })
            };
            let line = div()
                .flex()
                .gap(px(8.))
                .text_color(c.critical)
                .child(words)
                .child(Link::new(("again", number), "Try again", deal(true)))
                .child(Link::new(("give-up", number), "Delete", deal(false)));
            under(line, cx)
        });
        let is_failed = trouble.is_some();
        div()
            .w_full()
            .flex()
            .flex_col()
            .items_end()
            .child(said_bubble(number, &one.said, shape, !is_failed, &mut self.writings, cx))
            .children(trouble)
            .when(is_last && !is_failed, |this| {
                let light = Light::new("listening", px(16.)).working(true);
                this.child(div().w_full().flex().items_center().h(px(34.)).mt(px(8.)).child(light))
            })
            .into_any_element()
    }
}

impl Render for Timeline {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let transcripts: Vec<_> = self.transcripts.iter().map(|(transcript, _)| transcript.clone()).collect();
        let waits = transcripts.iter().find(|transcript| transcript.read(cx).talk().ready().is_none());
        if self.items.is_empty()
            && let Some(first) = waits
        {
            let waiting = first.read(cx).talk().show(cx, |_| div().into_any_element());
            return div().size_full().flex().flex_col().items_center().pt(px(40.)).px(px(28.)).child(waiting);
        }
        // This cannot be done while the list draws its rows.
        for transcript in &transcripts {
            if let Some(row) = transcript.update(cx, |transcript, _| transcript.folding()) {
                self.measure_rows(transcript, row..row + 1, cx);
                window.request_animation_frame();
            }
        }
        let trouble = transcripts.iter().find_map(|transcript| transcript.read(cx).trouble());
        let this = cx.entity();
        let opacity = transition("opened", 1.0_f32, smooth(), window, cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .opacity(opacity)
            .child(
                div().flex_1().min_h_0().w_full().child(
                    MessageScroller::new("talk", self.scroller.clone(), move |place, window, cx| {
                        this.update(cx, |this, cx| this.item(place, window, cx))
                    })
                    .with_row_style(StyleRefinement::default().pb(px(0.)).px(px(0.)))
                    .with_jump_button_label("Go to the newest")
                    .with_jump_button_style(look::jump(&style))
                    .size_full(),
                ),
            )
            .children(trouble.map(|words| {
                div().w_full().flex().justify_center().px(px(24.)).pb(px(12.)).child(
                    div()
                        .w_full()
                        .max_w(px(WIDTH))
                        .text_color(style.colors.critical)
                        .child(Notice::new(Tone::Critical, "That did not work").text(words)),
                )
            }))
    }
}
