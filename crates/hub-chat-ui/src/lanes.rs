//! A line of time with a lane for each one who works on something together: what each of them did when, in blocks, and the
//! messages that went from one to another. `hub_views::team` knows where everything goes.

use std::{rc::Rc, time::Duration};

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Div, FontWeight, Hsla, Pixels, Role, SharedString, Stateful, Window, div, px};
use hub_app::words;
use hub_client::protocol::ai::{
    ConversationKind, ConversationState,
    team::{Member, Passed, SpanKind, Team},
};
use hub_ui::{ActiveStyle, AssistantIcon, Button, Colors, Icon, Reachable, StyledText, high, wide};
use hub_views::{
    conversation::acts,
    team::{self, Axis, Block, Line},
};
use jiff::{SignedDuration, Timestamp};
use uuid::Uuid;

use crate::signs::icon_of;

/// How high a lane is, and the blocks in it.
const LANE: f32 = 46.;
const THIN_LANE: f32 = 34.;
const BLOCK: f32 = 18.;
const THIN_BLOCK: f32 = 12.;
const ROUND: f32 = 4.;
/// A block that is this wide has room for its icon, and then for its words.
const ROOM_FOR_ICON: f32 = 20.;
const ROOM_FOR_WORDS: f32 = 76.;
/// Around a lane, so that it is a row that people can point at.
const EDGE: f32 = 10.;
/// How much further in a helper is than its chat.
const BELOW: f32 = 18.;
/// The times over the lanes are this far apart.
const APART: f32 = 72.;
/// What a message is for the pointer, which is more than there is to see of it.
const AIM: f32 = 14.;
const DOT: f32 = 7.;
/// How far a dot is from the block that it belongs to.
const ABOVE: f32 = 5.5;

/// Somebody wants to see this conversation, and there the place with this entry.
pub type Choose = Rc<dyn Fn(Uuid, Option<Uuid>, &mut Window, &mut App)>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Above the field where people write: thin, and without the clock.
    Strip,
    Whole,
}

pub struct Lanes<'a> {
    pub teams: &'a [Team],
    /// On the clock of the hub.
    pub now: Timestamp,
    /// How wide all of it is.
    pub room: Pixels,
    pub kind: Kind,
    pub chosen: Option<Uuid>,
    /// The chat that is in view next to it.
    pub here: Option<Uuid>,
    /// What is behind it. Some blocks only have a breath of color, and a message that goes behind one must not show.
    pub ground: Hsla,
    pub choose: Choose,
    /// Puts a button into the lane of everyone who is at work.
    pub stop: Option<Rc<dyn Fn(Uuid, &mut App)>>,
}

/// How a kind of work looks: behind it, what is written on it, and around it.
fn paint(what: SpanKind, c: &Colors) -> (Hsla, Hsla, Option<Hsla>) {
    match what {
        SpanKind::Works => (c.accent_ground, c.on_accent, None),
        SpanKind::Writes => (c.accent.opacity(0.7), c.text, None),
        SpanKind::Thinks => (c.accent.opacity(0.38), c.text, None),
        // It often takes longer than everything else together, and nothing happens.
        SpanKind::Waits => (c.waiting_background, c.waiting_text, Some(c.waiting)),
        SpanKind::Fails => (c.critical_background, c.critical, Some(c.critical)),
        SpanKind::Other => (c.text_tertiary.opacity(0.4), c.text, None),
    }
}

/// What the assistant and its helpers write to each other. The words of the person stand out more.
fn message(c: &Colors) -> Hsla {
    c.text_tertiary
}

/// A piece of it, which still needs its size.
fn piece(what: SpanKind, c: &Colors) -> Div {
    let (ground, _, edge) = paint(what, c);
    div().bg(ground).when_some(edge, |this, edge| this.border_1().border_color(edge))
}

/// What a kind of work is called under the lanes.
fn name_of(what: SpanKind) -> &'static str {
    match what {
        SpanKind::Thinks => "Thinking",
        SpanKind::Writes => "Writing",
        SpanKind::Works => "Working",
        SpanKind::Waits => "Waiting for you",
        SpanKind::Fails => "Failed step",
        SpanKind::Other => "Other",
    }
}

/// What one of them does, as an icon.
pub fn sign(member: &Member, size: Pixels, cx: &App) -> AnyElement {
    let c = &cx.style().colors;
    let chat = &member.is.conversation;
    let quiet = |icon: Icon| icon.size(size).text_color(c.text_tertiary).into_any_element();
    match chat.state {
        ConversationState::Working => {
            AssistantIcon::new(("at-work", chat.id.as_u128() as u64), size).working(true).into_any_element()
        }
        ConversationState::Waiting => Icon::Comment.size(size).text_color(c.waiting_text).into_any_element(),
        ConversationState::Failed => Icon::Warning.size(size).text_color(c.waiting_text).into_any_element(),
        ConversationState::Idle if chat.kind != ConversationKind::Helper => quiet(Icon::Comment),
        ConversationState::Idle if member.is.was_stopped => quiet(Icon::Named("stop")),
        ConversationState::Idle => quiet(Icon::Check),
    }
}

/// The title of a conversation, or what the one is called that is in view.
fn title(member: &Member, here: Option<Uuid>) -> SharedString {
    let chat = &member.is.conversation;
    match chat.title.trim() {
        _ if here == Some(chat.id) => "This chat".into(),
        "" => "New chat".into(),
        title => SharedString::new(title),
    }
}

/// When something was, and how long it took.
fn when(from: Timestamp, until: Timestamp) -> String {
    // In whole seconds, so that nothing flickers.
    let took = (until.duration_since(from).as_millis().max(0) as u64 / 1000).max(1) * 1000;
    format!("{} · {}", words::time(from), acts::time(took))
}

/// Words that show over something in a lane, with a quieter line under them.
fn hint(lines: Vec<String>, below: String) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyView + 'static {
    move |window, cx| {
        let (lines, below) = (lines.clone(), below.clone());
        let draw = move |_: &mut Window, cx: &mut App| {
            let style = cx.style();
            let line = |words: &String| div().text_body(&style).child(SharedString::new(words.as_str()));
            let below = div().text_caption(&style).text_color(style.colors.text_secondary).child(below.clone());
            div()
                .max_w(wide(320.))
                .py(px(3.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .children(lines.iter().map(line))
                .child(below)
        };
        Tooltip::element(draw).build(window, cx)
    }
}

impl Lanes<'_> {
    fn lane(&self) -> Pixels {
        high(if self.kind == Kind::Whole { LANE } else { THIN_LANE })
    }

    /// How much of a lane is for the name of whoever it is.
    fn names(&self) -> Pixels {
        match self.kind {
            Kind::Whole => (self.room * 0.32).clamp(wide(172.), wide(300.)),
            Kind::Strip => (self.room * 0.5).clamp(wide(170.), wide(360.)),
        }
    }

    /// What is after the line of time.
    fn end(&self) -> Pixels {
        px(if self.stop.is_some() { 44. } else { EDGE })
    }

    /// All of it, and how often it has to be drawn while something goes on.
    pub fn draw(&self, cx: &App) -> (Div, Duration) {
        let track = (self.room - self.names() - self.end()).max(px(40.));
        let axis = Axis::of(self.teams, self.now, track.as_f32());
        let is_whole = self.kind == Kind::Whole;
        // Around those who work together there is more room, so that people see who belongs to whom.
        let is_large = |at: usize| self.teams[at].members.len() > 1;
        let teams = self.teams.iter().enumerate().map(|(at, team)| {
            let apart = if at > 0 && (is_large(at - 1) || is_large(at)) { 14. } else { 0. };
            self.team(team, &axis, track, cx).mt(px(apart))
        });
        let lanes = div()
            .relative()
            .w_full()
            .when(is_whole, |this| this.child(self.grid(&axis, cx)))
            .child(div().relative().w_full().flex().flex_col().children(teams))
            .when(is_whole, |this| this.children(self.pauses(&axis)));
        let marks = is_whole.then(|| self.marks(&axis, cx));
        (div().w_full().flex().flex_col().children(marks).child(lanes), axis.pace())
    }

    /// A thin line under each time, where nothing happened for long, and where it is now.
    fn grid(&self, axis: &Axis, cx: &App) -> Div {
        let c = &cx.style().colors;
        let line = |x: f32, width: f32| {
            div().absolute().top_0().bottom_0().left(self.names() + px(x)).w(px(width)).flex_none()
        };
        let marks = axis.marks(APART).into_iter().map(|(x, _)| line(x, 1.).bg(c.divider.opacity(0.6)));
        let pauses = axis.pauses().map(|(x, width, _)| line(x, width).bg(c.divider.opacity(0.22)));
        let now = self.teams.iter().any(team::is_busy);
        let now = now.then(|| line(axis.at(self.now), 1.5).rounded_full().bg(c.accent.opacity(0.5)));
        div().absolute().inset_0().children(marks).children(pauses).children(now)
    }

    /// Says how long the pauses were, for whoever points at one.
    fn pauses(&self, axis: &Axis) -> Vec<Stateful<Div>> {
        let pause = |(at, (x, width, took)): (usize, (f32, f32, SignedDuration))| {
            let words = format!("{} without any work", acts::time(took.as_millis().max(0) as u64 / 1000 * 1000));
            let place = div().id(("pause", at)).absolute().top_0().bottom_0().left(self.names() + px(x)).w(px(width));
            place.tooltip(move |window, cx| Tooltip::new(words.clone()).build(window, cx))
        };
        axis.pauses().enumerate().map(pause).collect()
    }

    /// The clock over the lanes.
    fn marks(&self, axis: &Axis, cx: &App) -> Div {
        let style = cx.style();
        let pauses = axis.pauses().map(|(x, width, _)| {
            let sign = Icon::More.size(px(14.)).text_color(style.colors.text_tertiary);
            let place = div().absolute().bottom_0().left(self.names() + px(x)).w(px(width));
            place.flex().justify_center().child(sign)
        });
        let marks = axis.marks(APART).into_iter().map(|(x, moment)| {
            div()
                .absolute()
                .left(self.names() + px(x))
                .whitespace_nowrap()
                .text_fine(&style)
                .text_color(style.colors.text_tertiary)
                .child(words::time(moment))
        });
        div().relative().flex_none().w_full().h(high(20.)).children(marks).children(pauses)
    }

    fn team(&self, team: &Team, axis: &Axis, track: Pixels, cx: &App) -> Stateful<Div> {
        let lanes = team.members.iter().map(|member| self.member(team, member, cx));
        let blocks = team.members.iter().enumerate().map(|(at, member)| {
            let blocks = team::blocks(&member.spans, axis, self.now);
            let blocks = blocks.iter().map(|block| self.block(member, block, cx));
            let place = div().id(("blocks", at)).absolute().left(self.names()).w(track);
            let place = place.top(self.lane() * at as f32).h(self.lane());
            place.children(blocks.collect::<Vec<_>>())
        });
        let lines = team::lines(team, axis);
        let paths = lines.iter().filter_map(|line| self.path(line, cx));
        let dots = lines.iter().map(|line| self.dot(team, line, cx));
        let lead = team.members.first().map_or(0, |member| member.is.conversation.id.as_u128() as u64);
        // A message goes behind the blocks that are on its way, so that people can read them.
        let place = div().id(("team", lead)).relative().w_full().flex().flex_col();
        place.children(lanes).children(paths).children(blocks).children(dots)
    }

    fn member(&self, team: &Team, member: &Member, cx: &App) -> Stateful<Div> {
        let style = cx.style();
        let c = &style.colors;
        let chat = &member.is.conversation;
        let (id, number) = (chat.id, chat.id.as_u128() as u64);
        let title = title(member, self.here);
        let is_waiting = matches!(chat.state, ConversationState::Waiting | ConversationState::Failed);
        let now = team::now(team, member);
        let words = match team::progress(member) {
            Some(progress) => format!("{progress} · {now}"),
            None => now,
        };
        let words: SharedString = words.lines().next().unwrap_or_default().to_owned().into();
        let name = div().truncate().text_body(&style).font_weight(FontWeight::MEDIUM).child(title.clone());
        let words = div()
            .min_w_0()
            .truncate()
            .text_caption(&style)
            .text_color(if is_waiting { c.waiting_text } else { c.text_secondary })
            .child(words);
        // Between other chats, people have to see whose helper it is.
        let is_lead = team.members.first().is_some_and(|lead| lead.is.conversation.id == id);
        let is_below = self.here.is_none() && self.kind == Kind::Whole && !is_lead;
        let is_whole = self.kind == Kind::Whole;
        let names = match is_whole {
            true => div().flex().flex_col().child(name).child(words),
            false => div().flex().items_baseline().gap(px(8.)).child(name.flex_none().max_w(wide(180.))).child(words),
        };
        let names = div()
            .flex_none()
            .w(self.names())
            .pl(px(if is_below { EDGE + BELOW } else { EDGE }))
            .pr(px(12.))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(div().flex_none().w(px(16.)).child(sign(member, px(16.), cx)))
            .child(names.flex_1().min_w_0());
        let stop = self.stop.clone().filter(|_| member.is.is_busy()).map(|stop| {
            Button::icon_only(("stop-helper", number), Icon::Named("stop"), "Stop").small().on_click(move |_, _, cx| {
                cx.stop_propagation();
                stop(id, cx);
            })
        });
        let choose = self.choose.clone();
        let is_chosen = self.chosen == Some(id);
        div()
            .id(("lane", number))
            .role(Role::Button)
            .aria_label(title)
            .aria_selected(is_chosen)
            .relative()
            .flex_none()
            .w_full()
            .h(self.lane())
            .flex()
            .items_center()
            .rounded(px(10.))
            .hover(|this| this.bg(c.subtle_hover))
            .when(is_chosen, |this| this.bg(c.selected))
            .reachable(cx)
            .on_click(move |_, window, cx| choose(id, None, window, cx))
            .child(names)
            .child(div().flex_1())
            .child(div().flex_none().w(self.end()).flex().justify_center().children(stop))
    }

    fn block(&self, member: &Member, block: &Block, cx: &App) -> Stateful<Div> {
        let style = cx.style();
        let of = member.is.conversation.id;
        let (_, on_it, _) = paint(block.what, &style.colors);
        let spans = &member.spans[block.first..block.first + block.count];
        let said = team::words(&member.spans, block);
        let has_words = self.kind == Kind::Whole
            && matches!(block.what, SpanKind::Works | SpanKind::Waits | SpanKind::Fails)
            && block.width >= ROOM_FOR_ICON;
        let inside = has_words.then(|| {
            let icon = match block.what {
                SpanKind::Waits => Icon::Comment,
                _ => icon_of(team::kinds(&member.spans, block).first().copied().unwrap_or_default()),
            };
            let words = (block.width >= ROOM_FOR_WORDS).then(|| team::name(&member.spans, block, self.now)).flatten();
            let words =
                words.map(|words| div().min_w_0().truncate().text_fine(&style).child(SharedString::from(words)));
            div()
                .size_full()
                .flex()
                .items_center()
                .gap(px(5.))
                .px(px(4.))
                .overflow_hidden()
                .text_color(on_it)
                .child(icon.size(px(12.)).flex_none())
                .children(words)
        });
        let until = spans.last().and_then(|span| span.until).unwrap_or(self.now);
        let below = when(spans[0].from, until);
        let entry = spans.iter().find_map(|span| span.entry);
        let choose = self.choose.clone();
        let round = px(ROUND.min(block.width / 2.));
        div()
            .id(("block", block.first))
            .absolute()
            .left(px(block.x))
            // All of the lane is there to point at, and not only what is painted.
            .top_0()
            .h_full()
            .w(px(block.width))
            .flex()
            .items_center()
            .cursor_pointer()
            .announced(said.first().cloned().unwrap_or_else(|| name_of(block.what).into()))
            .tooltip(hint(said, below))
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                choose(of, entry, window, cx);
            })
            .child(
                div()
                    .w_full()
                    .h(self.thick())
                    .rounded(round)
                    .bg(self.ground)
                    .child(piece(block.what, &style.colors).size_full().rounded(round).children(inside)),
            )
    }

    /// How high a block is.
    fn thick(&self) -> Pixels {
        high(if self.kind == Kind::Whole { BLOCK } else { THIN_BLOCK })
    }

    /// Where a message arrives: at the side of the block that it comes from.
    fn arrives(&self, line: &Line) -> Pixels {
        let away = self.thick() / 2. + px(ABOVE);
        let middle = self.middle(line.to);
        if line.from.is_some_and(|from| from > line.to) { middle + away } else { middle - away }
    }

    fn middle(&self, lane: usize) -> Pixels {
        self.lane() * (lane as f32 + 0.5)
    }

    /// The way of a message from one lane to another one.
    fn path(&self, line: &Line, cx: &App) -> Option<Div> {
        let (from, to) = (self.middle(line.from?), self.arrives(line));
        let (top, bottom) = (from.min(to), from.max(to));
        let x = self.names() + px(line.x);
        let ink = message(&cx.style().colors);
        Some(div().absolute().left(x - px(0.75)).top(top).h(bottom - top).w(px(1.5)).bg(ink))
    }

    /// A dot where a message arrived, which says what it was.
    fn dot(&self, team: &Team, line: &Line, cx: &App) -> Stateful<Div> {
        let c = &cx.style().colors;
        let passed = &team.messages[line.message];
        let ink = if line.from.is_none() { c.text } else { message(c) };
        let words = self.about(team, passed);
        let (to_whom, entry, choose) = (passed.to, passed.entry, self.choose.clone());
        div()
            .id(("message", line.message))
            .absolute()
            .left(self.names() + px(line.x - AIM / 2.))
            .top(self.arrives(line) - px(AIM / 2.))
            .size(px(AIM))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .occlude()
            .announced(words.clone())
            .tooltip(hint(vec![format!("“{}”", passed.text.trim())], words))
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                choose(to_whom, Some(entry), window, cx);
            })
            .child(div().size(px(DOT)).rounded_full().bg(ink))
    }

    /// Who wrote it to whom, and when.
    fn about(&self, team: &Team, passed: &Passed) -> String {
        let name = |id: Uuid| {
            let member = team.members.iter().find(|member| member.is.conversation.id == id);
            member.map(|member| title(member, self.here)).unwrap_or_default()
        };
        let time = words::time(passed.at);
        match passed.from {
            Some(from) => format!("{} to {} · {time}", name(from), name(passed.to)),
            None => format!("You to {} · {time}", name(passed.to)),
        }
    }
}

/// What the colors of the lanes mean, for those that are there.
pub fn legend(teams: &[Team], cx: &App) -> Div {
    const ALL: [SpanKind; 5] = [SpanKind::Thinks, SpanKind::Writes, SpanKind::Works, SpanKind::Waits, SpanKind::Fails];
    let style = cx.style();
    let c = &style.colors;
    let spans = || teams.iter().flat_map(|team| &team.members).flat_map(|member| &member.spans);
    let one = |sign: Div, name: &'static str| div().flex().items_center().gap(px(6.)).child(sign).child(name);
    let kinds = ALL.into_iter().filter(|what| spans().any(|span| span.what == *what));
    let kinds = kinds.map(|what| one(piece(what, c).size(px(10.)).rounded(px(3.)), name_of(what)));
    let has =
        |is_mine: bool| teams.iter().flat_map(|team| &team.messages).any(|passed| passed.from.is_none() == is_mine);
    let messages = [(true, "Your message", c.text), (false, "Message", message(c))];
    let messages = messages.into_iter().filter(|(is_mine, ..)| has(*is_mine));
    let messages = messages.map(|(_, name, ink)| one(div().size(px(DOT)).rounded_full().bg(ink), name));
    div()
        .flex()
        .flex_wrap()
        .gap_x(px(14.))
        .gap_y(px(4.))
        .text_caption(&style)
        .text_color(c.text_secondary)
        .children(kinds)
        .children(messages)
}
