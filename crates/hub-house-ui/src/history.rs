//! What a value was over time. Dragging moves through it, and Ctrl with the wheel, or two fingers, shows more or less of
//! it. Whatever the pointer is over says its value.

use std::{cell::Cell, ops::Range as Between, rc::Rc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Bounds, Context, Corners, Div, DragMoveEvent, Empty, FocusHandle, Hsla, KeyDownEvent, MouseMoveEvent,
    PathBuilder, Pixels, Point, Role, ScrollEvent, SharedString, Task, Window, canvas, div, fill, linear_color_stop,
    linear_gradient, point, px, relative, rgb, size,
};
use hub_app::{Account, AskHub, failure, words};
use hub_client::protocol::house::{AskGraph, Graph, GraphColumn, GraphKind, GraphMoment};
use hub_colors::Hue;
use hub_ui::{ActiveStyle, Reachable, Segmented, Style, StyledText, motion, region};
use hub_views::house::{Range, Span, exactly, in_their_unit, marks, of_key, scale, yes_or_no};
use jiff::{Timestamp, tz::TimeZone};
use serde_json::Value;
use uuid::Uuid;

/// One column of the graph is this wide.
const COLUMN: f32 = 2.;
/// It is not asked for again before that, however much a device says.
const BREATH: Duration = Duration::from_secs(1);
const LONGEST_BREATH: Duration = Duration::from_secs(60);
/// Below the graph, for the names of the moments.
const BELOW: f32 = 24.;
/// The least room for the name of a moment.
const NAME: f32 = 92.;
/// A dot at the very end needs this much beside it.
const DOT: f32 = 8.;
/// A device that was gone for less than this many pixels isn't worth words.
const GONE: f32 = 64.;

/// Where a graph stands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Place {
    /// On the page of the device, with all the room there is.
    Page,
    /// In a small window beside others.
    Beside,
    /// In a pane that is this high, where it is only to be looked at.
    Pane(Pixels),
}

pub struct History {
    device: Uuid,
    key: String,
    stands: Place,
    span: Span,
    /// The right end is now, and stays there.
    is_live: bool,
    loaded: Option<Rc<Stretch>>,
    trouble: Option<SharedString>,
    asks: Option<Task<()>>,
    /// Somebody has moved on since it was asked.
    asks_again: bool,
    /// Where the pointer is, from 0 on the left to 1 on the right.
    pointer: Option<f32>,
    /// What was shown when somebody began to drag, and where that was.
    held: Rc<Cell<Option<(Pixels, Span)>>>,
    place: Rc<Cell<Bounds<Pixels>>>,
    focus: FocusHandle,
    _goes_on: Task<()>,
}

/// What the hub has sent, which is more than is seen.
struct Stretch {
    span: Span,
    graph: Graph,
}

struct Moves(Uuid);

impl Render for Moves {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

fn now() -> f64 {
    Timestamp::now().as_millisecond() as f64
}

fn moment(at: f64) -> Timestamp {
    Timestamp::from_millisecond(at as i64).unwrap_or_default()
}

impl Stretch {
    /// Which columns are seen, and one more on each side.
    fn seen(&self, span: Span) -> Between<usize> {
        let count = self.graph.columns.len() as f64;
        let at = |at: f64| (self.span.share(at) * count).clamp(0., count);
        (at(span.from).floor() as usize).saturating_sub(1)..((at(span.to).ceil() as usize) + 1).min(count as usize)
    }

    /// Where the middle of a column is.
    fn middle(&self, column: usize) -> f64 {
        self.span.at((column as f64 + 0.5) / self.graph.columns.len() as f64)
    }

    fn column(&self, at: f64) -> Option<&GraphColumn> {
        let share = self.span.share(at);
        let column = (share * self.graph.columns.len() as f64).floor();
        (share >= 0.).then(|| self.graph.columns.get(column as usize)).flatten()
    }

    /// What it was at that moment, for what has no numbers.
    fn value(&self, at: f64) -> Option<&GraphMoment> {
        let moments = &self.graph.moments;
        let next = moments.partition_point(|moment| moment.at.as_millisecond() as f64 <= at);
        moments.get(next.checked_sub(1)?)
    }

    fn numbers(&self, span: Span) -> Option<(f64, f64)> {
        let numbers = self.graph.columns[self.seen(span)].iter().filter_map(|column| column.numbers);
        numbers.fold(None, |known, [low, high, _]| {
            let (lowest, highest) = known.unwrap_or((low, high));
            Some((low.min(lowest), high.max(highest)))
        })
    }

    /// The times in which the device was gone, after it was there.
    fn gone(&self, span: Span) -> Vec<(f64, f64)> {
        let seen = self.seen(span);
        let mut gone = Vec::new();
        let mut since: Option<usize> = None;
        let was_there = self.graph.columns[..seen.start].iter().any(|column| column.numbers.is_some());
        let mut is_known = was_there;
        for column in seen.clone() {
            match self.graph.columns[column].numbers {
                Some(_) => {
                    if let Some(first) = since.take() {
                        gone.push((self.middle(first), self.middle(column)));
                    }
                    is_known = true;
                }
                None if is_known && since.is_none() => since = Some(column),
                None => {}
            }
        }
        gone.extend(since.map(|first| (self.middle(first), self.span.to.min(now()))));
        gone.retain(|(from, to)| to > from);
        gone
    }
}

/// What a value is drawn in, by what it measures.
fn color(graph: &Graph, style: &Style) -> Hsla {
    let hue = match graph.unit.as_deref() {
        Some("°C") => Hue::Orange,
        Some("%" | "kPa" | "m³/h") => Hue::Blue,
        Some("W" | "Wh" | "kWh" | "V" | "A" | "mW" | "mV" | "mA" | "lx") => Hue::Yellow,
        Some("ppm" | "ppb" | "µg/m³") => Hue::Green,
        _ => return style.colors.accent,
    };
    rgb(hue.fill(style.dark)).into()
}

impl History {
    pub fn new(device: Uuid, key: String, stands: Place, cx: &mut Context<Self>) -> Self {
        let goes_on = cx.spawn(async move |this, cx| {
            loop {
                let Ok(wait) = this.update(cx, |this, _| this.breath()) else { return };
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |this, cx| this.renew(cx));
            }
        });
        let mut this = Self {
            device,
            key,
            stands,
            span: Span::last(Range::Day.length(), now()),
            is_live: true,
            loaded: None,
            trouble: None,
            asks: None,
            asks_again: false,
            pointer: None,
            held: Rc::default(),
            place: Rc::default(),
            focus: cx.focus_handle(),
            _goes_on: goes_on,
        };
        this.ask(cx);
        this
    }

    /// Shows another value of the device, at the same time.
    pub fn show(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.key != key {
            key.clone_into(&mut self.key);
            (self.loaded, self.asks, self.asks_again) = (None, None, false);
            self.ask(cx);
            cx.notify();
        }
    }

    /// It stands somewhere else from now on, or in more or less room.
    pub fn stand(&mut self, place: Place, cx: &mut Context<Self>) {
        if self.stands != place {
            self.stands = place;
            cx.notify();
        }
    }

    /// Until something new can be seen: that takes as long as one column stands for.
    fn breath(&self) -> Duration {
        let width = self.place.get().size.width.as_f32().max(200.);
        Duration::from_millis((self.span.length() / f64::from(width / COLUMN)) as u64).clamp(BREATH, LONGEST_BREATH)
    }

    /// Says that there may be something new.
    pub fn renew(&mut self, cx: &mut Context<Self>) {
        if self.is_live && self.held.get().is_none() {
            self.span = Span::last(self.span.length(), now());
            self.ask(cx);
            cx.notify();
        }
    }

    fn go(&mut self, span: Span, cx: &mut Context<Self>) {
        if span == self.span {
            return;
        }
        self.span = span;
        self.is_live = now() - span.to < span.length() / 200.;
        let is_enough = self.loaded.as_ref().is_some_and(|loaded| {
            // Whoever looks closer wants to see more.
            loaded.span.has(span) && loaded.span.length() < span.length() * 4.5
        });
        if !is_enough {
            self.ask(cx);
        }
        cx.notify();
    }

    fn ask(&mut self, cx: &mut Context<Self>) {
        if self.asks.is_some() {
            self.asks_again = true;
            return;
        }
        let span = self.span.wider(now());
        let width = f64::from(self.place.get().size.width.as_f32().max(320.) / COLUMN);
        let columns = (width * span.length() / self.span.length()).ceil() as u32;
        let ask = AskGraph { key: self.key.clone(), from: moment(span.from), to: moment(span.to), columns };
        let (session, device) = (Account::session(cx), self.device);
        let answer = cx.ask(async move { session.graph_device(device, &ask).await }, move |this, answer, cx| {
            this.asks = None;
            match answer {
                Ok(graph) => {
                    this.trouble = None;
                    this.loaded = Some(Rc::new(Stretch { span, graph: for_people(graph) }));
                }
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            if std::mem::take(&mut this.asks_again) {
                this.ask(cx);
            }
            cx.notify();
        });
        self.asks = Some(answer);
    }

    /// The name of the value, and what it is where the pointer is, or now.
    fn heading(&self, style: &Style) -> Div {
        let loaded = self.loaded.as_deref();
        let at = self.pointer.map(|pointer| self.span.at(f64::from(pointer)));
        let (value, when) = match (loaded, at) {
            (None, _) => (" ".to_owned(), " ".to_owned()),
            (Some(loaded), Some(at)) => (says(&self.key, loaded, at), words::when(moment(at))),
            (Some(Stretch { graph, .. }), None) => {
                let last = graph.last.as_ref().filter(|last| !last.is_gone);
                let last = last.or_else(|| graph.moments.iter().rev().find(|moment| !moment.is_gone));
                match last {
                    Some(last) if graph.shows == GraphKind::Events => ("Last time".into(), words::when(last.at)),
                    Some(last) => {
                        let unit = graph.unit.as_deref();
                        let value = match last.value {
                            Value::Bool(is_so) => yes_or_no(graph, is_so).into(),
                            _ => of_key(&self.key, &last.value, unit, region()),
                        };
                        (value, format!("Last changed {}", words::ago(last.at)))
                    }
                    None => ("No data".into(), "Nothing was recorded yet".into()),
                }
            }
        };
        let name = loaded.map(|loaded| loaded.graph.name.clone()).filter(|name| !name.is_empty() && name != "On");
        div()
            .flex_1()
            .min_w_0()
            .child(div().truncate().text_strong(style).child(name.unwrap_or_else(|| "History".into())))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(8.))
                    .child(div().min_w_0().truncate().text_title(style).child(value))
                    .child(div().flex_none().text_caption(style).child(when)),
            )
    }

    fn ranges(&self, cx: &mut Context<Self>) -> Segmented {
        let names = Range::ALL.map(|range| SharedString::from(range.name())).into();
        let selected = Range::of(self.span).and_then(|range| Range::ALL.iter().position(|one| *one == range));
        let this = cx.entity();
        Segmented::of("range", names, selected.unwrap_or(usize::MAX), move |index, _, cx| {
            let Some(range) = Range::ALL.get(index) else { return };
            this.update(cx, |this, cx| {
                // Around what somebody looks at, or until now.
                let end = if this.is_live { now() } else { this.span.at(0.5) + range.length() / 2. };
                this.go(Span::last(range.length(), end.min(now())), cx);
            });
        })
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let now = now();
        let span = match event.keystroke.key.as_str() {
            "left" => self.span.pan(-0.25, now),
            "right" => self.span.pan(0.25, now),
            "+" | "=" => self.span.zoom(0.5, 0.5, now),
            "-" => self.span.zoom(0.5, 2., now),
            "end" => Span::last(self.span.length(), now),
            _ => return,
        };
        cx.stop_propagation();
        self.go(span, cx);
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let (place, by) = (self.plot(), event.delta.pixel_delta(px(20.)));
        let width = place.size.width.as_f32().max(1.);
        let span = if event.modifiers.secondary(cx) {
            let share = ((event.position.x - place.left()).as_f32() / width).clamp(0., 1.);
            self.span.zoom(f64::from(share), f64::from((-by.y.as_f32() / 160.).clamp(-1., 1.).exp()), now())
        } else if by.x.as_f32().abs() > by.y.as_f32().abs() {
            self.span.pan(f64::from(-by.x.as_f32() / width), now())
        } else {
            // The page scrolls.
            return;
        };
        cx.stop_propagation();
        self.go(span, cx);
    }

    fn on_drag(&mut self, event: &DragMoveEvent<Moves>, _: &mut Window, cx: &mut Context<Self>) {
        if event.drag(cx).0 != self.device {
            return;
        }
        let at = event.event.position.x;
        let (from, span) = self.held.get().unwrap_or((at, self.span));
        self.held.set(Some((from, span)));
        self.pointer = None;
        let width = self.plot().size.width.as_f32().max(1.);
        self.go(span.pan(f64::from((from - at).as_f32() / width), now()), cx);
    }

    /// How much there is beside the graph on the right: the scale of numbers, or half a dot.
    fn beside(&self) -> f32 {
        let Some(loaded) = &self.loaded else { return 0. };
        match loaded.graph.shows {
            GraphKind::Numbers => {
                let unit = loaded.graph.unit.as_deref();
                let ticks = loaded.numbers(self.span).map(|(low, high)| scale(&loaded.graph, low, high));
                let ticks = ticks.unwrap_or_default();
                let words = ticks.into_iter().map(|tick| exactly(&tick.into(), unit.map(plain_unit), region()));
                let longest = words.map(|words| words.chars().count()).max().unwrap_or_default();
                // In steps, so that the graph doesn't move with every digit.
                2. * DOT + (longest as f32 * 6.2 / 12.).ceil() * 12.
            }
            GraphKind::Events => DOT,
            GraphKind::YesOrNo | GraphKind::Words => 0.,
        }
    }

    /// Where the values are drawn, without what is beside them.
    fn plot(&self) -> Bounds<Pixels> {
        let mut place = self.place.get();
        place.size.width = (place.size.width - px(self.beside())).max(px(0.));
        place
    }

    /// Everything that is drawn over the ground, for the kind of values that it is.
    fn drawing(&self, high: f32, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let whole = div().absolute().inset_0();
        let Some(loaded) = self.loaded.clone() else { return whole };
        let (span, tint) = (self.span, color(&loaded.graph, &style));
        match loaded.graph.shows {
            GraphKind::Numbers => {
                let Some((lowest, highest)) = loaded.numbers(span) else { return whole };
                let ticks = scale(&loaded.graph, lowest, highest);
                let (bottom, top) = (ticks[0], ticks[ticks.len() - 1]);
                // The scale glides when something higher comes into view.
                let of = |name: &str| SharedString::from(format!("{name} {}", self.key));
                let low = motion::follow(of("low"), bottom as f32, motion::USUAL, window, cx);
                let above = motion::follow(of("high"), top as f32, motion::USUAL, window, cx);
                let height =
                    move |value: f64| ((value as f32 - low) / (above - low).max(f32::EPSILON)).clamp(-0.2, 1.2);
                let unit = loaded.graph.unit.clone();
                let lines = ticks.into_iter().enumerate().filter_map(|(index, tick)| {
                    const TALL: f32 = 14.;
                    let (share, c) = (height(tick), &style.colors);
                    let up = high * (1. - share);
                    let line = div().absolute().left_0().right_0().top(px(up)).h(px(1.)).bg(c.divider.opacity(0.06));
                    // Every second one is enough where there is little room.
                    let has_name = high > 130. || index % 2 == 0;
                    let name = has_name.then(|| {
                        let words = exactly(&tick.into(), unit.as_deref().map(plain_unit), region());
                        let name =
                            div().absolute().left(relative(1.)).ml(px(2. * DOT)).h(px(TALL)).flex().items_center();
                        name.top(px((up - TALL / 2.).max(0.))).whitespace_nowrap().text_fine(&style).child(words)
                    });
                    // Those that are still on their way in or out would lie over something else.
                    (-0.02..=1.02).contains(&share).then(|| div().child(line).children(name))
                });
                let lines: Vec<_> = lines.collect();
                let drawn = canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| paint_numbers(&loaded, span, bounds, &height, tint, window),
                );
                whole.child(cut(drawn.size_full())).children(lines)
            }
            GraphKind::YesOrNo => whole.child(
                canvas(|_, _, _| (), move |bounds, (), window, _| paint_yes(&loaded, span, bounds, tint, window))
                    .size_full(),
            ),
            GraphKind::Events => whole.child(cut(canvas(
                |_, _, _| (),
                move |bounds, (), window, _| paint_events(&loaded, span, bounds, tint, window),
            )
            .size_full())),
            GraphKind::Words => whole.children(self.words(&loaded, &style)),
        }
    }

    /// One block for each thing that was so, with the words on it.
    fn words(&self, loaded: &Stretch, style: &Style) -> Vec<AnyElement> {
        const HUES: [Hue; 7] = [Hue::Blue, Hue::Orange, Hue::Green, Hue::Purple, Hue::Cyan, Hue::Yellow, Hue::Pink];
        let graph = &loaded.graph;
        if graph.moments.is_empty() && graph.columns.iter().any(|column| column.count > 0) {
            let words = div().size_full().flex().items_center().justify_center().text_body(style);
            return vec![words.child("Too many changes to show. Zoom in to see them.").into_any_element()];
        }
        let mut known: Vec<&Value> = Vec::new();
        let width = self.plot().size.width.as_f32();
        // It can say the same several times, such as after each start of the hub.
        let is_same = |a: &GraphMoment, b: &GraphMoment| a.value == b.value && a.is_gone == b.is_gone;
        let runs: Vec<&GraphMoment> = graph.moments.chunk_by(is_same).map(|run| &run[0]).collect();
        let ends = runs.iter().skip(1).map(|next| next.at.as_millisecond() as f64).chain([now()]);
        let mut blocks = Vec::new();
        for (moment, end) in runs.iter().zip(ends) {
            if moment.is_gone {
                continue;
            }
            let number = known.iter().position(|value| **value == moment.value).unwrap_or_else(|| {
                known.push(&moment.value);
                known.len() - 1
            });
            let share = |at: f64| self.span.share(at).clamp(0., 1.) as f32;
            let (from, to) = (share(moment.at.as_millisecond() as f64), share(end));
            if to <= from {
                continue;
            }
            let color: Hsla = rgb(HUES[number % HUES.len()].fill(style.dark)).into();
            let words = of_key(&self.key, &moment.value, graph.unit.as_deref(), region());
            let has_room = (to - from) * width > 44.;
            blocks.push(
                div()
                    .absolute()
                    .top(relative(0.2))
                    .bottom(relative(0.2))
                    .left(relative(from))
                    .w(relative(to - from))
                    .px(px(0.5))
                    .child(
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .rounded(px(6.))
                            .overflow_hidden()
                            .bg(color.opacity(0.24))
                            .when(has_room, |this| {
                                this.px(px(8.)).child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_caption(style)
                                        .text_color(style.colors.text)
                                        .child(words),
                                )
                            }),
                    )
                    .into_any_element(),
            );
        }
        blocks
    }

    /// The names of the moments below, and where the device was gone.
    fn time(&self, high: f32, style: &Style) -> Vec<AnyElement> {
        let c = &style.colors;
        let width = self.plot().size.width.as_f32().max(1.);
        let most = (width / NAME).floor().max(1.) as usize;
        let marks = marks(self.span, most, &TimeZone::system(), region()).into_iter().map(|mark| {
            let left = self.span.share(mark.at) as f32;
            let line = div().absolute().top_0().h(px(high)).left(relative(left)).w(px(1.));
            let line = line.bg(c.divider.opacity(if mark.is_big { 0.12 } else { 0.05 }));
            // Half a name says nothing.
            let has_room = left * width > 26. && (1. - left) * width > 26.;
            let name = div()
                .absolute()
                .top(px(high + 6.))
                .left(relative(left))
                .ml(px(-NAME / 2.))
                .w(px(NAME))
                .text_center()
                .text_caption(style)
                .when(mark.is_big, |this| this.text_color(c.text))
                .child(mark.words);
            div().child(line).when(has_room, |this| this.child(name)).into_any_element()
        });
        let mut all: Vec<AnyElement> = marks.collect();
        let gone = self.loaded.as_ref().map(|loaded| loaded.gone(self.span)).unwrap_or_default();
        all.extend(gone.into_iter().map(|(from, to)| {
            let share = |at: f64| self.span.share(at).clamp(0., 1.) as f32;
            let (from, to) = (share(from), share(to));
            div()
                .absolute()
                .top_0()
                .h(px(high))
                .left(relative(from))
                .w(relative(to - from))
                .flex()
                .items_center()
                .justify_center()
                .bg(c.subtle_hover)
                .when((to - from) * width > GONE, |this| this.child(div().text_caption(style).child("Offline")))
                .into_any_element()
        }));
        all
    }

    /// A line where the pointer is, with a dot on the value.
    fn at_pointer(&self, style: &Style) -> Option<Div> {
        let pointer = self.pointer?;
        let line = div().absolute().top_0().bottom_0().left(relative(pointer)).w(px(1.));
        Some(line.bg(style.colors.text_tertiary))
    }
}

/// What is before or after the time that is shown isn't seen, except for the half of a dot at its end.
fn cut(drawn: impl IntoElement) -> Div {
    let inside = div().absolute().top_0().bottom_0().left(px(DOT)).right(px(DOT)).child(drawn);
    div().absolute().top_0().bottom_0().left(px(-DOT)).right(px(-DOT)).overflow_hidden().child(inside)
}

/// `°` says it all beside a graph.
fn plain_unit(unit: &str) -> &str {
    if unit.starts_with('°') { "°" } else { unit }
}

/// In the units that people count in here.
fn for_people(mut graph: Graph) -> Graph {
    let unit = graph.unit.take();
    let of = |number: f64| in_their_unit(number, unit.as_deref(), region()).0;
    if in_their_unit(0., unit.as_deref(), region()).1 != unit.as_deref() {
        for numbers in graph.columns.iter_mut().filter_map(|column| column.numbers.as_mut()) {
            *numbers = numbers.map(of);
        }
        for moment in graph.moments.iter_mut().chain(&mut graph.last) {
            if let Some(number) = moment.value.as_f64() {
                moment.value = of(number).into();
            }
        }
    }
    graph.unit = in_their_unit(0., unit.as_deref(), region()).1.map(str::to_owned);
    graph
}

/// What the value was at a moment.
fn says(key: &str, loaded: &Stretch, at: f64) -> String {
    let (graph, column) = (&loaded.graph, loaded.column(at));
    let unit = graph.unit.as_deref();
    let number = |number: f64| {
        // As exact as anybody can see.
        let digits = if number.abs() < 10. { 100. } else { 10. };
        exactly(&((number * digits).round() / digits).into(), unit, region())
    };
    match (graph.shows, column.and_then(|column| column.numbers)) {
        (GraphKind::Numbers, Some([low, high, average])) => match (number(low), number(high)) {
            (low, high) if low == high => low,
            (low, high) => format!("{} ({low} to {high})", number(average)),
        },
        (GraphKind::YesOrNo, Some([.., share])) if share > 0. && share < 1. => {
            format!("{} for {}% of the time", yes_or_no(graph, true), (share * 100.).round().max(1.))
        }
        (GraphKind::YesOrNo, Some([.., share])) => yes_or_no(graph, share > 0.).into(),
        (GraphKind::Events, _) => match column.map_or(0, |column| column.count) {
            0 => "No events".into(),
            count => words::many(count as usize, "event", "events"),
        },
        (GraphKind::Words, _) => match loaded.value(at) {
            Some(moment) if moment.is_gone => "Offline".into(),
            Some(moment) => of_key(key, &moment.value, unit, region()),
            None => "No data".into(),
        },
        _ => "No data".into(),
    }
}

/// The highest and the lowest of each column as a band, and the average as a line in it.
fn paint_numbers(
    loaded: &Stretch,
    span: Span,
    bounds: Bounds<Pixels>,
    height: &impl Fn(f64) -> f32,
    color: Hsla,
    window: &mut Window,
) {
    let place = |column: usize, value: f64| -> Point<Pixels> {
        let across = span.share(loaded.middle(column)) as f32;
        bounds.origin + point(bounds.size.width * across, bounds.size.height * (1. - height(value)))
    };
    let mut run: Vec<(usize, [f64; 3])> = Vec::new();
    let seen = loaded.seen(span);
    for column in seen.start..=seen.end {
        let numbers = if column < seen.end { loaded.graph.columns[column].numbers } else { None };
        if let Some(numbers) = numbers {
            run.push((column, numbers));
            continue;
        }
        let run = std::mem::take(&mut run);
        let (Some((first, _)), Some((last, end))) = (run.first(), run.last()) else { continue };
        let averages = || run.iter().map(|(column, [.., average])| place(*column, *average));
        if run.len() > 1 {
            let mut below = PathBuilder::fill();
            below.move_to(point(place(*first, 0.).x, bounds.bottom()));
            averages().for_each(|at| below.line_to(at));
            below.line_to(point(place(*last, 0.).x, bounds.bottom()));
            below.close();
            let shade = linear_gradient(
                180.,
                linear_color_stop(color.opacity(0.26), 0.),
                linear_color_stop(color.opacity(0.02), 1.),
            );
            below.build().into_iter().for_each(|below| window.paint_path(below, shade));
            if run.iter().any(|(_, [low, high, _])| place(0, *low).y - place(0, *high).y > px(1.5)) {
                let mut band = PathBuilder::fill();
                band.move_to(place(*first, run[0].1[1]));
                run.iter().for_each(|(column, [_, high, _])| band.line_to(place(*column, *high)));
                run.iter().rev().for_each(|(column, [low, ..])| band.line_to(place(*column, *low)));
                band.close();
                band.build().into_iter().for_each(|band| window.paint_path(band, color.opacity(0.28)));
            }
            let mut line = PathBuilder::stroke(px(2.));
            for (index, at) in averages().enumerate() {
                if index == 0 { line.move_to(at) } else { line.line_to(at) }
            }
            line.build().into_iter().for_each(|line| window.paint_path(line, color));
        }
        // Where things are now. It is also all there is of a single value.
        if run.len() == 1 || column >= loaded.graph.columns.len() {
            let at = place(*last, end[2]);
            for (radius, color) in [(7., color.opacity(0.25)), (4., color)] {
                let dot =
                    Bounds { origin: at - point(px(radius), px(radius)), size: size(px(2. * radius), px(2. * radius)) };
                window.paint_quad(fill(dot, color).corner_radii(px(radius)));
            }
        }
    }
}

/// A block for each time in which it was so. Where it changed often, the block is as high as the share of the time.
fn paint_yes(loaded: &Stretch, span: Span, bounds: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    let high = bounds.size.height.as_f32() * 0.6;
    let floor = bounds.top() + px(bounds.size.height.as_f32() * 0.8);
    let wide = 1. / loaded.graph.columns.len() as f64;
    let across = |column: usize| {
        let share = span.share(loaded.span.at(column as f64 * wide)).clamp(0., 1.) as f32;
        bounds.left() + bounds.size.width * share
    };
    let share = |column: usize| loaded.graph.columns[column].numbers.map(|[.., share]| share as f32);
    let seen = loaded.seen(span);
    let mut column = seen.start;
    while column < seen.end {
        let (first, of) = (column, share(column));
        while column < seen.end && share(column) == of {
            column += 1;
        }
        let Some(of) = of else { continue };
        let (left, right) = (across(first), across(column));
        // Something that was so for a second is seen as well.
        let block = |height: f32, color: Hsla, window: &mut Window| {
            let width = (right - left).max(px(1.));
            let place = Bounds { origin: point(left, floor - px(height)), size: size(width, px(height)) };
            let round = px((width.as_f32() / 2.).min(4.).min(height / 2.));
            window.paint_quad(fill(place, color).corner_radii(Corners::all(round)));
        };
        if of > 0. {
            block((high * of).max(3.), color.opacity(0.75), window)
        } else {
            block(2., color.opacity(0.35), window)
        }
    }
}

/// A line for each time that it happened, or as many as fit into a column as one that is higher.
fn paint_events(loaded: &Stretch, span: Span, bounds: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    let seen = loaded.seen(span);
    let most = loaded.graph.columns[seen.clone()].iter().map(|column| column.count).max().unwrap_or(0).max(1);
    let floor = bounds.top() + px(bounds.size.height.as_f32() * 0.8);
    for column in seen {
        let count = loaded.graph.columns[column].count;
        let across = span.share(loaded.middle(column)) as f32;
        if count == 0 || !(0. ..=1.).contains(&across) {
            continue;
        }
        let high = bounds.size.height.as_f32() * 0.6 * (0.45 + 0.55 * count as f32 / most as f32);
        let at = point(bounds.left() + bounds.size.width * across, floor - px(high));
        window.paint_quad(fill(
            Bounds { origin: at - point(px(1.), px(0.)), size: size(px(2.), px(high)) },
            color.opacity(0.55),
        ));
        let dot = Bounds { origin: at - point(px(4.), px(4.)), size: size(px(8.), px(8.)) };
        window.paint_quad(fill(dot, color).corner_radii(px(4.)));
    }
}

impl Render for History {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let is_flat = self.loaded.as_ref().is_some_and(|loaded| loaded.graph.shows != GraphKind::Numbers);
        let high = match (self.stands, is_flat) {
            (Place::Beside, false) => 120.,
            (Place::Beside, true) => 72.,
            (Place::Page, false) => 240.,
            (Place::Page, true) => 110.,
            (Place::Pane(room), _) => (room.as_f32() - BELOW).max(24.),
        };
        let (measured, view) = (self.place.clone(), cx.entity());
        let measure = canvas(
            move |bounds, _, cx| {
                let was = measured.replace(bounds);
                if (was.size.width - bounds.size.width).abs() > px(1.) {
                    cx.defer(move |cx| view.update(cx, |this, cx| this.measured(cx)));
                }
            },
            |_, (), _, _| {},
        );
        if let Place::Pane(_) = self.stands {
            // The names of the times and values are there, and everything else is on the page.
            let drawn = div().absolute().top_0().left_0().right_0().h(px(high));
            let plot = div().absolute().top_0().bottom_0().left_0().right(px(self.beside()));
            let plot = plot.children(self.time(high, &style)).child(drawn.child(self.drawing(high, window, cx)));
            return div().relative().w_full().h(px(high + BELOW)).child(measure.absolute().inset_0()).child(plot);
        }
        let heading = self.heading(&style);
        let ranges = self.ranges(cx);
        let held = self.held.clone();
        let name = self.loaded.as_ref().map(|loaded| loaded.graph.name.clone()).unwrap_or_default();
        let graph = div()
            .id("graph")
            .role(Role::Image)
            .aria_label(format!("History of {}", name.to_lowercase()))
            .track_focus(&self.focus)
            .relative()
            .w_full()
            .h(px(high + BELOW))
            .reachable(cx)
            .cursor_crosshair()
            .on_key_down(cx.listener(Self::on_key))
            .on_scroll(cx.listener(Self::on_scroll))
            .on_drag(Moves(self.device), move |_, _, _, cx| {
                held.set(None);
                cx.new(|_| Empty)
            })
            .on_drag_move(cx.listener(Self::on_drag))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button.is_none() {
                    this.held.set(None);
                    let place = this.plot();
                    let share = (event.position.x - place.left()) / place.size.width.max(px(1.));
                    this.pointer = Some(share.clamp(0., 1.));
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(|this, is_over: &bool, _, cx| {
                if !is_over {
                    this.pointer = None;
                    cx.notify();
                }
            }))
            .child(measure.absolute().inset_0())
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .right(px(self.beside()))
                    .children(self.time(high, &style))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .right_0()
                            .h(px(high))
                            .child(self.drawing(high, window, cx))
                            .children(self.at_pointer(&style)),
                    ),
            );
        let trouble = self.trouble.clone().map(|words| div().text_caption(&style).child(words));
        let whole = div().flex().flex_col().w_full().gap(px(14.));
        match self.stands == Place::Beside {
            true => whole.child(heading).child(graph).child(div().flex().justify_center().child(ranges)),
            false => whole.child(div().flex().items_start().gap(px(16.)).child(heading).child(ranges)).child(graph),
        }
        .children(trouble)
    }
}

impl History {
    /// It knows how wide it is, so it can say how much it needs.
    fn measured(&mut self, cx: &mut Context<Self>) {
        self.ask(cx);
        cx.notify();
    }
}
