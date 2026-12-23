//! Everything that was said to the AI and by it, in the order of time: one chat, made of as many conversations as there
//! were topics. The window of a single topic is the same with only that one in it.

use std::ops::Range;

use gpui_kit::base::motion::transition;
use gpui_kit::component::message_scroller::{MessageScroller, MessageScrollerState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, StyleRefinement, Subscription, Window, div, px};
use hub_ui::{ActiveStyle, Notice, Tone};

use crate::{
    motion::smooth,
    talk::Row,
    transcript::{Moved, Transcript, WIDTH},
};

pub struct Timeline {
    transcripts: Vec<(Entity<Transcript>, Subscription)>,
    items: Vec<Item>,
    scroller: Entity<MessageScrollerState>,
}

#[derive(Clone, PartialEq)]
enum Item {
    Row(Entity<Transcript>, usize),
}

impl Timeline {
    pub fn of(transcript: Entity<Transcript>, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            transcripts: Vec::new(),
            items: Vec::new(),
            scroller: cx.new(|cx| MessageScrollerState::new(0, cx)),
        };
        this.add(transcript, cx);
        this
    }

    fn add(&mut self, transcript: Entity<Transcript>, cx: &mut Context<Self>) {
        let moves = cx.subscribe(&transcript, |this, transcript, moved, cx| this.follow(&transcript, moved, cx));
        self.transcripts.push((transcript, moves));
        self.arrange(cx);
    }

    fn follow(&mut self, transcript: &Entity<Transcript>, moved: &Moved, cx: &mut Context<Self>) {
        match moved {
            Moved::Rows(changed) => {
                self.arrange(cx);
                self.measure(transcript, changed.clone(), cx);
            }
            Moved::Found(row) => {
                let found = self.items.iter().position(|item| *item == Item::Row(transcript.clone(), *row));
                if let Some(place) = found {
                    self.scroller.update(cx, |scroller, cx| scroller.scroll_to_item(place, cx));
                }
            }
            Moved::End => self.scroller.update(cx, |scroller, cx| scroller.scroll_to_end(cx)),
            Moved::Hold => self
                .scroller
                .update(cx, |scroller, cx| drop(scroller.scroll_to_offset(scroller.logical_scroll_top(), cx))),
        }
        cx.notify();
    }

    /// The list measures a row once, so it has to hear when one has another height.
    fn measure(&self, transcript: &Entity<Transcript>, rows: Range<usize>, cx: &mut Context<Self>) {
        for (place, item) in self.items.iter().enumerate() {
            if matches!(item, Item::Row(of, row) if of == transcript && rows.contains(row)) {
                self.scroller.update(cx, |scroller, cx| scroller.remeasure_items(place..place + 1, cx));
            }
        }
    }

    /// Puts everything in the order of time and only touches what moved.
    fn arrange(&mut self, cx: &mut Context<Self>) {
        let mut items = Vec::new();
        for (transcript, _) in &self.transcripts {
            let dates = transcript.read(cx).dates();
            items.extend(dates.iter().enumerate().map(|(row, at)| (*at, Item::Row(transcript.clone(), row))));
        }
        items.sort_by_key(|(at, _)| *at);
        let items: Vec<Item> = items.into_iter().map(|(_, item)| item).collect();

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

    fn item(&mut self, place: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(item) = self.items.get(place).cloned() else { return div().into_any_element() };
        let is_person = |item: &Item| match item {
            Item::Row(transcript, row) => matches!(transcript.read(cx).rows().get(*row), Some(Row::Person(_))),
        };
        let before = place.checked_sub(1).and_then(|before| self.items.get(before));
        let gap = match (is_person(&item), before.map(is_person)) {
            (_, None) => 12.,
            (true, Some(true)) => 8.,
            (true, Some(false)) => 32.,
            (false, Some(true)) => 24.,
            (false, Some(false)) => 14.,
        };
        let is_last = place + 1 == self.items.len();
        let content = match item {
            Item::Row(transcript, row) => transcript.update(cx, |transcript, cx| transcript.row(row, window, cx)),
        };
        div()
            .w_full()
            .flex()
            .justify_center()
            .px(px(28.))
            .pt(px(gap))
            .when(is_last, |this| this.pb(px(28.)))
            .child(content)
            .into_any_element()
    }
}

impl Render for Timeline {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let transcripts: Vec<_> = self.transcripts.iter().map(|(transcript, _)| transcript.clone()).collect();
        if let [only] = transcripts.as_slice()
            && only.read(cx).talk().ready().is_none()
        {
            let waiting = only.read(cx).talk().show(cx, |_| div().into_any_element());
            return div().size_full().flex().flex_col().items_center().pt(px(40.)).px(px(28.)).child(waiting);
        }
        // This cannot be done while the list draws its rows.
        for transcript in &transcripts {
            if let Some(row) = transcript.update(cx, |transcript, _| transcript.folding()) {
                self.measure(transcript, row..row + 1, cx);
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
                    .with_row_style(StyleRefinement::default().pb(px(0.)))
                    .with_jump_button_label("Go to the newest")
                    .size_full(),
                ),
            )
            .children(trouble.map(|words| {
                div().w_full().flex().justify_center().px(px(28.)).pb(px(12.)).child(
                    div()
                        .w_full()
                        .max_w(px(WIDTH))
                        .text_color(style.colors.critical)
                        .child(Notice::new(Tone::Critical, "That did not work").text(words)),
                )
            }))
    }
}
