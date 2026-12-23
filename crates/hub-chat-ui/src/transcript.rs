//! One conversation, from the first word to what the AI is doing right now.

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::base::motion::{MotionReveal, transition};
use gpui_kit::component::{
    message_scroller::{MessageScroller, MessageScrollerState},
    shimmer::ShimmerText,
    text::{TextView, TextViewState},
};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, Entity, SharedString, StyleRefinement, Transformation, Window, div,
    percentage, px, svg,
};
use hub_app::{Account, Loaded, failure, go_to_screen_called, online};
use hub_client::protocol::ai::{
    AiEvent, Answer, Call, Computer, Conversation, ConversationKind, ConversationState, WaitsFor,
};
use hub_client::protocol::ai::{Content, NewConversation, NewMessage};
use hub_elements_ui::{Live, Program, Room};
use hub_ui::{ActiveStyle, Button, Icon, Kind, Light, Notice, StyledText, Tone, paper};
use jiff::Timestamp;
use uuid::Uuid;

use crate::{
    look,
    motion::{FOLDING, appear, quick, smooth},
    talk::{Built, Effect, Row, Said, Shown, Step, StepKind, StepState, Talk},
};

/// As wide as lines can be and still be easy to read.
pub const WIDTH: f32 = 744.;

/// How long a place that was found is lit up.
const SHINING: Duration = Duration::from_millis(1600);

pub struct Transcript {
    /// None until the hub has given the conversation one.
    pub id: Option<Uuid>,
    talk: Loaded<Talk>,
    /// What came while the conversation was being loaded.
    missed: Vec<AiEvent>,
    rows: Vec<Row>,
    /// When rows appeared that were not there from the beginning.
    born: HashMap<usize, Instant>,
    scroller: Entity<MessageScrollerState>,
    texts: HashMap<usize, Entity<TextViewState>>,
    /// The pieces of answers that were in view, by the calls that made them.
    pieces: HashMap<SharedString, Entity<Live>>,
    opened: HashSet<Fold>,
    /// The row that is opening or closing, and since when.
    folding: Option<(usize, Instant)>,
    copied: Option<(usize, Instant)>,
    /// Something that was found and should come into view once it is loaded.
    wanted: Option<Uuid>,
    /// The row that was found, lit up for a moment.
    shining: Option<(usize, Instant)>,
    /// Said in the conversation itself, such as that a message did not get to the hub.
    trouble: Option<SharedString>,
}

/// Something that can be folded open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Fold {
    Work(usize),
    Step(usize, usize),
}

impl Transcript {
    pub fn open(id: Uuid, cx: &mut Context<Self>) -> Self {
        let mut this = Self::empty(Some(id), Loaded::Loading, cx);
        this.load(cx);
        this
    }

    /// Starts a new conversation with these words. They are in view at once, whatever the hub says later.
    pub fn begin(
        content: Vec<Content>,
        model: Option<String>,
        computer: Option<Computer>,
        cx: &mut Context<Self>,
    ) -> Self {
        let now = Timestamp::now();
        let conversation = Conversation {
            id: Uuid::nil(),
            title: String::new(),
            kind: ConversationKind::Chat,
            parent: None,
            state: ConversationState::Idle,
            problem: None,
            model: model.clone(),
            computer: computer.clone(),
            archived: false,
            created_at: now,
            updated_at: now,
        };
        let details = hub_client::protocol::ai::ConversationDetails {
            conversation,
            entries: vec![],
            calls: vec![],
            queued: vec![],
            draft: None,
        };
        let mut this = Self::empty(None, Loaded::Ready(Talk::new(details)), cx);
        this.show_sending(&content, cx);
        let ai = Account::session(cx).ai();
        let call = async move {
            let conversation = ai.start(&NewConversation { model, computer, ..Default::default() }).await?;
            let queued = ai.send(conversation.id, &message(content)).await?;
            Ok((conversation, queued))
        };
        let answer = online(cx, call);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| match answer {
                Ok((conversation, queued)) => {
                    this.id = Some(conversation.id);
                    if let Loaded::Ready(talk) = &mut this.talk {
                        talk.conversation = conversation;
                        talk.sent(Some(queued));
                    }
                    // Events only find their way here once the id is known, so some may have been missed.
                    this.load(cx);
                }
                Err(error) => this.did_not_send(&error, cx),
            })
        })
        .detach();
        this
    }

    fn empty(id: Option<Uuid>, talk: Loaded<Talk>, cx: &mut Context<Self>) -> Self {
        Self {
            id,
            talk,
            missed: Vec::new(),
            rows: Vec::new(),
            born: HashMap::new(),
            scroller: cx.new(|cx| MessageScrollerState::new(0, cx)),
            texts: HashMap::new(),
            pieces: HashMap::new(),
            opened: HashSet::new(),
            folding: None,
            copied: None,
            wanted: None,
            shining: None,
            trouble: None,
        }
    }

    /// Scrolls to what was said in this entry.
    pub fn reveal(&mut self, entry: Uuid, cx: &mut Context<Self>) {
        self.wanted = Some(entry);
        self.bring_into_view(cx);
    }

    fn bring_into_view(&mut self, cx: &mut Context<Self>) {
        let Some((talk, entry)) = self.talk.ready().zip(self.wanted) else { return };
        self.wanted = None;
        let Some(row) = talk.row_of(entry) else { return };
        self.shining = Some((row, Instant::now()));
        self.scroller.update(cx, |scroller, cx| scroller.scroll_to_item(row, cx));
        cx.notify();
    }

    pub fn show_trouble(&mut self, words: SharedString, cx: &mut Context<Self>) {
        self.trouble = Some(words);
        cx.notify();
    }

    pub fn conversation(&self) -> Option<&Conversation> {
        self.talk.ready().map(|talk| &talk.conversation)
    }

    pub fn is_working(&self) -> bool {
        self.talk.ready().is_some_and(Talk::is_working)
    }

    /// The question that the next words of the person answer.
    pub fn question(&self) -> Option<Uuid> {
        self.rows.iter().find_map(|row| match row {
            Row::Wait(Call { id, waits_for: Some(WaitsFor::Question { .. }), .. }) => Some(*id),
            _ => None,
        })
    }

    pub fn load(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.id else { return };
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { ai.conversation(id).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(details) => {
                        let is_first = this.talk.ready().is_none();
                        let mut talk = Talk::new(details);
                        for event in std::mem::take(&mut this.missed) {
                            talk.apply(event);
                        }
                        this.talk = Loaded::Ready(talk);
                        this.arrange(!is_first, cx);
                        this.bring_into_view(cx);
                    }
                    Err(error) => {
                        let words = failure(&error, cx);
                        if this.talk.ready().is_none() {
                            this.talk = Loaded::Failed(words);
                        }
                    }
                }
                cx.notify();
            })
        })
        .detach();
    }

    pub fn apply(&mut self, event: AiEvent, cx: &mut Context<Self>) {
        let Loaded::Ready(talk) = &mut self.talk else {
            self.missed.push(event);
            return;
        };
        match talk.apply(event) {
            Effect::Nothing => {}
            Effect::Changed => self.arrange(true, cx),
            Effect::Stale => self.load(cx),
        }
    }

    pub fn send(&mut self, content: Vec<Content>, cx: &mut Context<Self>) {
        let Some(id) = self.id else { return };
        self.trouble = None;
        self.show_sending(&content, cx);
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { ai.send(id, &message(content)).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| match answer {
                Ok(queued) => {
                    if let Loaded::Ready(talk) = &mut this.talk {
                        talk.sent(Some(queued));
                    }
                    this.arrange(true, cx);
                }
                Err(error) => this.did_not_send(&error, cx),
            })
        })
        .detach();
    }

    fn show_sending(&mut self, content: &[Content], cx: &mut Context<Self>) {
        if let Loaded::Ready(talk) = &mut self.talk {
            talk.sending(content);
        }
        self.arrange(true, cx);
        self.scroller.update(cx, |scroller, cx| scroller.scroll_to_end(cx));
    }

    fn did_not_send(&mut self, error: &hub_client::Error, cx: &mut Context<Self>) {
        self.trouble = Some(failure(error, cx));
        if let Loaded::Ready(talk) = &mut self.talk {
            talk.sent(None);
        }
        self.arrange(true, cx);
    }

    pub fn answer(&mut self, call: Uuid, answer: Answer, cx: &mut Context<Self>) {
        if let Loaded::Ready(talk) = &mut self.talk {
            talk.answered(call);
        }
        self.arrange(true, cx);
        let ai = Account::session(cx).ai();
        self.ask(async move { ai.answer(call, &answer).await }, cx);
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.id else { return };
        let ai = Account::session(cx).ai();
        self.ask(async move { ai.stop(id).await.map(drop) }, cx);
    }

    fn go_on(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.id else { return };
        let ai = Account::session(cx).ai();
        self.ask(async move { ai.go_on(id).await }, cx);
    }

    fn take_back(&mut self, queued: Uuid, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        self.ask(async move { ai.take_back(queued).await.map(drop) }, cx);
    }

    /// Asks the hub for something whose result comes as an event.
    fn ask(
        &mut self,
        call: impl Future<Output = Result<(), hub_client::Error>> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let answer = online(cx, call);
        cx.spawn(async move |this, cx| {
            if let Err(error) = answer.await {
                this.update(cx, |this, cx| {
                    this.trouble = Some(failure(&error, cx));
                    this.load(cx);
                    cx.notify();
                })?;
            }
            gpui_kit::Result::<()>::Ok(())
        })
        .detach();
    }

    /// Finds out what changed in the conversation and only touches that.
    fn arrange(&mut self, is_live: bool, cx: &mut Context<Self>) {
        let rows = self.talk.ready().map(Talk::rows).unwrap_or_default();
        let same = |(a, b): &(&Row, &Row)| a == b;
        let start = rows.iter().zip(&self.rows).take_while(same).count();
        let rest = rows.len().min(self.rows.len()) - start;
        let end = rows.iter().rev().zip(self.rows.iter().rev()).take(rest).take_while(same).count();
        let (old, new) = (self.rows.len() - end, rows.len() - end);
        if start == old && start == new {
            return;
        }

        for row in &rows[start..new] {
            if let Row::Answer { number, text, .. } = row
                && let Some(state) = self.texts.get(number)
            {
                state.update(cx, |state, cx| state.set_text(text, cx));
            }
        }
        if is_live {
            for index in start..new {
                let was = self.rows.get(index).filter(|_| index < old).map(Row::is_like);
                if was != Some(rows[index].is_like()) {
                    self.born.insert(index, Instant::now());
                }
            }
        }
        self.rows = rows;
        self.scroller.update(cx, |scroller, cx| {
            if old == new {
                scroller.remeasure_items(start..new, cx);
            } else {
                scroller.splice(start..old, new - start, cx);
            }
        });
        cx.notify();
    }

    fn toggle(&mut self, fold: Fold, row: usize, cx: &mut Context<Self>) {
        if !self.opened.remove(&fold) {
            self.opened.insert(fold);
        }
        // What was clicked stays where it is, also at the end of the conversation.
        self.scroller.update(cx, |scroller, cx| scroller.scroll_to_offset(scroller.logical_scroll_top(), cx));
        self.folding = Some((row, Instant::now()));
        cx.notify();
    }

    /// The list measures a row once, so it has to hear about one that is opening for as long as that takes. This cannot
    /// be done while the list draws its rows.
    fn keep_measuring(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some((row, since)) = self.folding else { return };
        self.scroller.update(cx, |scroller, cx| scroller.remeasure_items(row..row + 1, cx));
        if since.elapsed() > FOLDING {
            self.folding = None;
        } else {
            window.request_animation_frame();
        }
    }

    fn row(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.rows.get(index).cloned() else { return div().into_any_element() };
        let is_last = index + 1 == self.rows.len();
        let gap = match (&row, index.checked_sub(1).and_then(|before| self.rows.get(before))) {
            (_, None) => 12.,
            (Row::Person(_), Some(Row::Person(_))) => 8.,
            (Row::Person(_), _) => 32.,
            (_, Some(Row::Person(_))) => 24.,
            _ => 14.,
        };
        let content = match row {
            Row::Person(said) => self.person(index, said, cx),
            Row::Answer { number, text, is_writing } => {
                let is_end =
                    is_last || matches!(self.rows.get(index + 1), Some(Row::Person(_) | Row::Built(_) | Row::Piece(_)));
                self.answer_text(number, text, is_writing, is_end, cx)
            }
            Row::Work { number, steps } => self.work(index, number, &steps, window, cx),
            Row::Piece(shown) => match self.piece(&shown, cx) {
                Some(piece) => div().w_full().py(px(4.)).child(piece).into_any_element(),
                None => div().into_any_element(),
            },
            Row::Built(built) => screen_card(index, built, cx).into_any_element(),
            Row::Wait(call) => self.wait(call, cx),
            Row::Beginning => status("Thinking", cx).into_any_element(),
            Row::Notice(text) => aside(Icon::Clock, text, cx).into_any_element(),
            Row::Interrupted => aside(Icon::Info, "Stopped here".into(), cx).into_any_element(),
            Row::Shortened => shortened(cx).into_any_element(),
            Row::Problem(problem) => self.problem(problem, cx),
        };
        let born = self.born.get(&index).copied();
        let line =
            div().w_full().flex().justify_center().px(px(28.)).pt(px(gap)).when(is_last, |this| this.pb(px(28.)));
        let lit = match self.shining {
            Some((row, since)) if row == index && since.elapsed() < SHINING => {
                window.request_animation_frame();
                1. - since.elapsed().as_secs_f32() / SHINING.as_secs_f32()
            }
            _ => 0.,
        };
        let block = div().relative().w_full().max_w(px(WIDTH));
        let block = block
            .when(lit > 0., |this| {
                let glow = cx.style().colors.selected.opacity(lit);
                this.child(div().absolute().inset(px(-10.)).rounded(px(18.)).bg(glow))
            })
            .child(content);
        line.child(appear(block, born, px(10.), window, cx)).into_any_element()
    }

    /// Something of an answer that people can use. It runs on the hub from when it comes into view for the first time.
    fn piece(&mut self, shown: &Shown, cx: &mut Context<Self>) -> Option<Entity<Live>> {
        if let Some(piece) = self.pieces.get(&shown.call) {
            return Some(piece.clone());
        }
        let conversation = self.id?;
        let call = shown.call.clone();
        let this = cx.weak_entity();
        let program = Program {
            name: format!("What you showed as “{}”", shown.title).into(),
            room: Room::Between,
            is_live: shown.is_live,
            touch: Rc::new(move |session, touch| {
                let call = call.clone();
                Box::pin(async move { session.ai().piece(conversation, &call, &touch).await })
            }),
            // The conversation simply goes on.
            ask: Rc::new(move |words, cx| {
                let _ = this.update(cx, |this, cx| this.send(vec![Content::Text { text: words }], cx));
            }),
        };
        let piece = cx.new(|cx| Live::new(program, cx));
        let call = shown.call.clone();
        cx.observe(&piece, move |this, _, cx| {
            let is_it = |row: &Row| matches!(row, Row::Piece(shown) if shown.call == call);
            if let Some(row) = this.rows.iter().position(is_it) {
                this.scroller.update(cx, |scroller, cx| scroller.remeasure_items(row..row + 1, cx));
            }
        })
        .detach();
        self.pieces.insert(shown.call.clone(), piece.clone());
        Some(piece)
    }

    fn person(&mut self, index: usize, said: Said, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let waits = said.queued.filter(|_| self.is_working());
        let pictures = match said.images {
            0 => None,
            1 => Some("1 picture".to_owned()),
            count => Some(format!("{count} pictures")),
        };
        let bubble = div()
            .max_w(px(WIDTH * 0.8))
            .px(px(16.))
            .py(px(10.))
            .rounded(px(20.))
            .rounded_br(px(6.))
            .bg(c.selected)
            .border_1()
            .border_color(c.selected_border)
            .text_size(look::text_size(&style))
            .line_height(look::line_height(&style))
            .text_color(c.text)
            .when(waits.is_some() || said.is_sending, |this| this.opacity(0.62))
            .children(pictures.map(|words| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_caption(&style)
                    .child(Icon::Attach.size(px(14.)))
                    .child(words)
            }))
            .when(!said.text.is_empty(), |this| {
                this.child(gpui_kit::base::SelectableText::new(("said", index), said.text.clone()))
            });
        div()
            .w_full()
            .flex()
            .flex_col()
            .items_end()
            .gap(px(4.))
            .child(bubble)
            .children(waits.map(|queued| {
                div().flex().items_center().gap(px(4.)).text_caption(&style).child("Not read yet").child(
                    Button::icon_only(("take-back", index), Icon::Undo, "Take back")
                        .on_click(cx.listener(move |this, _, _, cx| this.take_back(queued, cx))),
                )
            }))
            .into_any_element()
    }

    fn answer_text(
        &mut self,
        number: usize,
        text: SharedString,
        is_writing: bool,
        is_end: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = cx.style();
        let state = self.texts.entry(number).or_insert_with(|| cx.new(|cx| TextViewState::markdown(&text, cx))).clone();
        let words = TextView::new(&state)
            .selectable(true)
            .stream_fade(is_writing)
            .style(look::markdown(&style, cx))
            .text_size(look::text_size(&style))
            .line_height(look::line_height(&style))
            .text_color(style.colors.text);
        let copied = self.copied.is_some_and(|(copied, at)| copied == number && at.elapsed().as_secs() < 2);
        let copy = Button::icon_only(
            ("copy", number),
            if copied { Icon::Check } else { Icon::Copy },
            if copied { "Copied" } else { "Copy" },
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
            this.copied = Some((number, Instant::now()));
            cx.notify();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_secs(2)).await;
                this.update(cx, |_, cx| cx.notify())
            })
            .detach();
        }));
        let group = SharedString::from(format!("answer-{number}"));
        div()
            .group(group.clone())
            .w_full()
            .flex()
            .flex_col()
            .child(words)
            .when(is_end && !is_writing, |this| {
                this.child(
                    div()
                        .flex()
                        .h(px(32.))
                        .mt(px(4.))
                        .ml(px(-8.))
                        .text_color(style.colors.text_secondary)
                        .when(!copied, |this| this.opacity(0.).group_hover(group, |this| this.opacity(1.)))
                        .child(copy),
                )
            })
            .into_any_element()
    }

    /// What the AI did, in one line that opens up.
    fn work(
        &mut self,
        index: usize,
        number: usize,
        steps: &[Step],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let fold = Fold::Work(number);
        let is_open = self.opened.contains(&fold);
        let running = steps.iter().rev().find(|step| step.state == StepState::Running);
        let did = || steps.iter().filter(|step| step.kind != StepKind::Thinking);
        let words: SharedString = match (did().next_back(), did().count()) {
            _ if running.is_some() => running.map(|step| step.title.clone()).unwrap_or_default(),
            (None, _) => "Thought about it".into(),
            (Some(last), 1) => last.title.clone(),
            (Some(last), count) => {
                let more = count - 1;
                format!("{} and {more} more step{}", last.title, if more == 1 { "" } else { "s" }).into()
            }
        };
        let openness = transition(
            SharedString::from(format!("work-{number}")),
            if is_open { 1.0_f32 } else { 0. },
            quick(),
            window,
            cx,
        );
        let front = if running.is_some() {
            Light::new(("work-light", number), px(16.)).working(true).into_any_element()
        } else if did().any(|step| step.state == StepState::Failed) {
            Icon::Warning.size(px(16.)).text_color(c.waiting_text).into_any_element()
        } else {
            did().next_back().map_or(StepKind::Thinking, |step| step.kind).icon().size(px(16.)).into_any_element()
        };
        let line = div()
            .id(("work-line", number))
            .flex()
            .items_center()
            .gap(px(10.))
            .max_w_full()
            .ml(px(-10.))
            .px(px(10.))
            .h(px(34.))
            .rounded(px(10.))
            .cursor_pointer()
            .hover(|this| this.bg(c.subtle_hover))
            .text_color(c.text_secondary)
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(fold, index, cx)))
            .child(front)
            .child(match running {
                Some(_) => shimmer(words, cx).into_any_element(),
                None => div().text_body(&style).text_color(c.text_secondary).truncate().child(words).into_any_element(),
            })
            .child(
                svg()
                    .path("icons/chevron-right.svg")
                    .flex_none()
                    .size(px(14.))
                    .text_color(c.text_tertiary)
                    .with_transformation(Transformation::rotate(percentage(0.25 * openness))),
            );
        let list = (openness > 0.).then(|| {
            let all: Vec<AnyElement> = steps
                .iter()
                .enumerate()
                .map(|(place, step)| self.step(index, (number, place), place + 1 == steps.len(), step, cx))
                .collect();
            let list = div().w_full().flex().flex_col().pt(px(6.)).pb(px(4.)).children(all).opacity(openness);
            MotionReveal::new(("work-steps", number), openness, list.into_any_element())
        });
        div().flex().flex_col().items_start().w_full().child(line).children(list).into_any_element()
    }

    /// One step, as a point on a line from the first to the last one.
    fn step(
        &self,
        index: usize,
        (work, place): (usize, usize),
        is_last: bool,
        step: &Step,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let is_thought = step.kind == StepKind::Thinking;
        let fold = Fold::Step(work, place);
        let is_open = self.opened.contains(&fold);
        let has_more = !is_thought && !(step.input.is_empty() && step.output.is_empty());
        let icon = match step.state {
            StepState::Running => Light::new(("step-light", place), px(14.)).working(true).into_any_element(),
            StepState::Failed => Icon::Warning.size(px(14.)).text_color(c.waiting_text).into_any_element(),
            StepState::Done => step.kind.icon().size(px(14.)).text_color(c.text_tertiary).into_any_element(),
        };
        let title = div()
            .id(("step", place))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_body(&style)
            .text_color(c.text_secondary)
            .child(step.title.clone())
            .when(has_more, |this| {
                this.cursor_pointer()
                    .hover(|this| this.text_color(c.text))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(fold, index, cx)))
            });
        let exact = |name: &'static str, text: &SharedString| {
            (!text.is_empty()).then(|| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(div().text_caption(&style).text_color(c.text_tertiary).child(name))
                    .child(
                        look::exact(&style)
                            .id((name, place))
                            .max_h(px(220.))
                            .overflow_y_scroll()
                            .child(shortened_text(text)),
                    )
            })
        };
        div()
            .relative()
            .flex()
            .gap(px(12.))
            .w_full()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .flex_none()
                    .w(px(16.))
                    .pt(px(3.))
                    .child(icon)
                    .when(!is_last, |this| this.child(div().flex_1().w(px(1.)).mt(px(5.)).mb(px(1.)).bg(c.divider))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(6.))
                    .pb(px(12.))
                    .map(|this| {
                        if is_thought {
                            let thoughts = div().text_body(&style).text_color(c.text_secondary);
                            this.child(thoughts.w_full().child(step.output.clone()))
                        } else {
                            this.child(title)
                        }
                    })
                    .when(is_open, |this| {
                        this.children(exact("What it did", &step.input)).children(exact("What came back", &step.output))
                    }),
            )
            .into_any_element()
    }

    /// The AI needs an answer.
    fn wait(&mut self, call: Call, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let id = call.id;
        let head = |icon: Icon, question: String| {
            div()
                .flex()
                .gap(px(12.))
                .child(icon.size(px(16.)).mt(px(2.)).text_color(c.accent_text))
                .child(div().flex_1().min_w_0().text_strong(&style).line_height(px(22.)).child(question))
        };
        let radius = style.metrics.card_radius;
        let card =
            div().relative().rounded(radius).child(paper(radius)).w_full().flex().flex_col().gap(px(14.)).p(px(18.));
        match call.waits_for {
            Some(WaitsFor::Approval { question, details, can_always }) => {
                let button = |name: &'static str, label: &'static str, answer: Answer| {
                    Button::new((name, id.as_u128() as u64), label)
                        .on_click(cx.listener(move |this, _, _, cx| this.answer(id, answer.clone(), cx)))
                };
                card.child(head(Icon::Shield, question))
                    .when(!details.trim().is_empty(), |this| {
                        this.child(
                            look::exact(&style)
                                .id("details")
                                .max_h(px(180.))
                                .overflow_y_scroll()
                                .child(SharedString::from(details)),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .child(button("once", "Allow", Answer::AllowOnce).primary())
                            .child(button("here", "Allow in this chat", Answer::AllowInConversation))
                            .when(can_always, |this| this.child(button("always", "Always allow", Answer::AllowAlways)))
                            .child(div().flex_1())
                            .child(
                                button("deny", "Don't allow", Answer::Deny { text: String::new() }).kind(Kind::Subtle),
                            ),
                    )
                    .into_any_element()
            }
            Some(WaitsFor::Question { question, choices }) => {
                let choices: Vec<_> = choices
                    .into_iter()
                    .enumerate()
                    .map(|(place, choice)| {
                        let words = SharedString::from(choice.clone());
                        div()
                            .id(("choice", place))
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .px(px(14.))
                            .min_h(px(42.))
                            .rounded(px(12.))
                            .border_1()
                            .border_color(c.control_border)
                            .bg(c.control)
                            .cursor_pointer()
                            .hover(|this| this.bg(c.control_hover).border_color(c.accent_text.opacity(0.5)))
                            .active(|this| this.bg(c.control_pressed))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.answer(id, Answer::Text { text: choice.clone() }, cx);
                            }))
                            .child(div().flex_1().text_body(&style).child(words))
                            .child(Icon::ChevronRight.size(px(12.)).text_color(c.text_tertiary))
                    })
                    .collect();
                let hint = if choices.is_empty() { "Write your answer below" } else { "Or write something else below" };
                card.child(head(Icon::Sparkle, question))
                    .when(!choices.is_empty(), |this| this.child(div().flex().flex_col().gap(px(8.)).children(choices)))
                    .child(div().text_caption(&style).child(hint))
                    .into_any_element()
            }
            _ => div().into_any_element(),
        }
    }

    fn problem(&mut self, problem: SharedString, cx: &mut Context<Self>) -> AnyElement {
        let has_stopped = self.conversation().is_some_and(|c| c.state == ConversationState::Failed);
        if !has_stopped {
            return aside(Icon::Clock, problem, cx).into_any_element();
        }
        Notice::new(Tone::Caution, "The AI could not go on")
            .text(problem)
            .child(
                div()
                    .flex()
                    .pt(px(8.))
                    .child(Button::new("go-on", "Try again").on_click(cx.listener(|this, _, _, cx| this.go_on(cx)))),
            )
            .into_any_element()
    }
}

impl Render for Transcript {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        if self.talk.ready().is_none() {
            let waiting = self.talk.show(cx, |_| div().into_any_element());
            return div().size_full().flex().flex_col().items_center().pt(px(40.)).px(px(28.)).child(waiting);
        }
        self.keep_measuring(window, cx);
        let this = cx.entity();
        let trouble = self.trouble.clone();
        let opacity = transition("opened", 1.0_f32, smooth(), window, cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .opacity(opacity)
            .child(
                div().flex_1().min_h_0().w_full().child(
                    MessageScroller::new("talk", self.scroller.clone(), move |index, window, cx| {
                        this.update(cx, |this, cx| this.row(index, window, cx))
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

fn message(content: Vec<Content>) -> NewMessage {
    let time_zone = jiff::tz::TimeZone::system().iana_name().map(str::to_owned);
    NewMessage { content, time_zone, ..Default::default() }
}

/// The light, and what the AI is doing.
fn status(words: &'static str, cx: &App) -> impl IntoElement + use<> {
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .h(px(34.))
        .child(Light::new("beginning", px(16.)).working(true))
        .child(shimmer(words.into(), cx))
}

fn shimmer(words: SharedString, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    let bright = style.colors.text;
    div()
        .text_body(&style)
        .text_color(style.colors.text_tertiary)
        .min_w_0()
        .child(ShimmerText::new(words).highlight_color(bright).duration(std::time::Duration::from_millis(1800)))
}

fn aside(icon: Icon, words: SharedString, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    div()
        .flex()
        .gap(px(10.))
        .text_body(&style)
        .text_color(style.colors.text_tertiary)
        .child(icon.size(px(14.)).mt(px(3.)))
        .child(div().flex_1().min_w_0().child(words))
}

/// What somebody got, ready to be opened.
fn screen_card(index: usize, built: Built, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    let c = &style.colors;
    let note = match (built.is_changed, built.is_for_all) {
        (true, _) => "Changed just now",
        (_, true) => "New in everybody's app",
        (_, false) => "New in your app, only for you",
    };
    let (name, radius) = (built.name.clone(), px(18.));
    div()
        .id(("built", index))
        .relative()
        .flex()
        .items_center()
        .gap(px(14.))
        .w_full()
        .max_w(px(430.))
        .p(px(14.))
        .rounded(radius)
        .cursor_pointer()
        .child(paper(radius))
        .hover(|this| this.bg(c.subtle_hover))
        .on_click(move |_, _, cx| go_to_screen_called(name.clone(), cx))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(42.))
                .rounded(px(13.))
                .bg(c.selected)
                .border_1()
                .border_color(c.selected_border)
                .child(Icon::Named("layout-grid").size(px(20.)).text_color(c.accent_text)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(div().text_strong(&style).truncate().child(built.name))
                .child(div().text_caption(&style).child(note)),
        )
        .child(div().text_body(&style).text_color(c.accent_text).child("Open"))
        .child(svg().path("icons/chevron-right.svg").flex_none().size(px(16.)).text_color(c.accent_text))
}

fn shortened(cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    let line = || div().flex_1().h(px(1.)).bg(style.colors.divider);
    div()
        .flex()
        .items_center()
        .gap(px(14.))
        .py(px(6.))
        .text_caption(&style)
        .text_color(style.colors.text_tertiary)
        .child(line())
        .child("From here on the AI remembers the essence of the above")
        .child(line())
}

/// Long results are for the AI. People who open one want to see what kind of thing it is.
fn shortened_text(text: &SharedString) -> SharedString {
    const MOST: usize = 4000;
    match text.char_indices().nth(MOST) {
        Some((end, _)) => format!("{}\n…", &text[..end]).into(),
        None => text.clone(),
    }
}
