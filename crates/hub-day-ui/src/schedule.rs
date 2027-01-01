//! When everybody at home is busy, as a widget: who that is, and what they have on from when to when. Those with the same
//! plans share a row, so that the faces are large enough to know them from a step away.

use std::ops::RangeInclusive;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, FontWeight, Pixels, Role, SharedString, Size, Stateful, Window, div, px,
};
use hub_calendar_ui::{
    Tint,
    board::{about, letters},
    day, open_event, show_family,
};
use hub_client::protocol::Person;
use hub_ui::{
    ActiveStyle, Avatar, HomeTile, Icon, LEAST_FACE, StyledText, faces_wide, high, region, tile_faces, tile_more,
    tile_name,
};
use hub_views::{
    calendar::{
        plans::Plan,
        schedule::{Row, rows, takes_time},
    },
    hours::{Scale, Side, Together, Words, arrange_within, hour_on, span},
};
use jiff::{ZonedDateTime, civil::Date};

use crate::Today;

/// Somebody has at least this much, and at most that. Both are for [`high`].
const ROW: f32 = 29.;
const ROOMY: f32 = 84.;
/// From this on, the time is below the name of an event, for [`high`].
const TWO_LINES: f32 = 38.;
/// From this on, a long name takes two lines, for [`high`].
const THREE_LINES: f32 = 52.;
/// Events at the same time are below each other, each in a line of this height, for [`high`].
const LINE: f32 = 20.;
/// The hours below the rows, for [`high`].
const HOURS: f32 = 18.;
/// The largest face. It grows with the row that it is in.
const FACE: Pixels = px(34.);
/// Of more people than this, the last place says how many more there are.
const FACES: usize = 3;
/// Between the faces and what is on.
const APART: Pixels = px(10.);

/// The hours that are written below the rows. One at the edge would stick out.
fn written(scale: Scale) -> impl Iterator<Item = (i8, f32)> {
    let all = (0..24_i8).step_by(4).map(move |hour| (hour, scale.x(f32::from(hour))));
    all.filter(move |(_, at)| (scale.width * 0.03..scale.width * 0.97).contains(at))
}

/// None as long as nobody is known.
pub fn schedule(today: &Today, room: Size<Pixels>, cx: &App) -> Option<AnyElement> {
    let people = today.people(cx);
    if people.is_empty() {
        return None;
    }
    let (date, now) = (today.date(), ZonedDateTime::now());
    // Anybody in the room sees it.
    let plans = today.everybody().read(cx).on(date, cx).unwrap_or_default().into_iter();
    let mut plans: Vec<Plan> = plans.filter(takes_time).map(Plan::covered).collect();
    plans.sort_by_key(|plan| plan.occurrence.starts_at);

    let all = rows(&people, &plans);
    let inside = HomeTile::inside(room);
    let hours = if plans.is_empty() { px(0.) } else { high(HOURS) };
    let most = ((inside.height - hours) / high(ROW)).floor().max(1.) as usize;
    let count = all.len().min(most);
    let row = ((inside.height - hours) / count as f32).floor().clamp(high(ROW), high(ROOMY));
    let face = (row - px(10.)).clamp(LEAST_FACE, FACE);
    let (shown, hidden) = all.split_at(count);
    let (busy, free): (Vec<_>, Vec<_>) = shown.iter().partition(|row| !row.plans.is_empty());

    // Everything that is on begins at the same place.
    let is_all = |row: &Row| row.people.len() == people.len() && people.len() > FACES;
    let places = |row: &Row| if is_all(row) { 1 } else { row.people.len().min(FACES) };
    let aside = faces_wide(busy.iter().map(|row| places(row)).max().unwrap_or(0), face) + APART;
    let zone = now.time_zone();
    let spans = plans.iter().map(|plan| span(date, &plan.occurrence, zone)).filter(|(from, until)| until - from < 24.);
    let scale = Scale::around(spans, f32::from(inside.width - aside));
    let page = Page { date, now: &now, scale, row };

    let busy_rows = busy.iter().map(|its| {
        let faces = if is_all(its) { everyone(face) } else { faces(&its.people, FACES, face, cx) };
        let faces = div().flex().flex_none().items_center().w(aside).h_full().child(faces);
        div().flex().flex_none().h(row).child(faces).child(page.track(its, cx))
    });
    let busy_rows: Vec<_> = busy_rows.collect();
    let behind = div().absolute().top_0().bottom_0().left(aside).right_0().children(page.mark(cx));
    let busy_rows = (!busy.is_empty()).then(|| {
        let rows = div().relative().flex().flex_col().child(behind).children(busy_rows);
        div().flex().flex_col().flex_none().child(rows).child(below(scale, cx).ml(aside))
    });
    let free = free.into_iter().map(|its| {
        let most = ((inside.width - px(80.)) / (faces_wide(2, face) - face)).floor().max(1.) as usize;
        let words = if row >= high(TWO_LINES) {
            // Who it is, their faces say as well. That they have nothing on is only here.
            let names = div().truncate().text_strong(&cx.style()).child(SharedString::from(names(&its.people)));
            let words = div().flex().flex_col().flex_1().min_w_0().child(names);
            words.child(div().truncate().text_caption(&cx.style()).child("No events")).into_any_element()
        } else {
            div().text_note(&cx.style()).child("No events").into_any_element()
        };
        let faces = faces(&its.people, most, face, cx);
        div().flex().flex_none().items_center().gap(APART).h(row).child(faces).child(words)
    });

    // In the evening it is about the next day already.
    let other = (date != now.date()).then(|| div().flex_none().child(day(date, now.date())));
    let more = tile_more(hidden.iter().map(|row| row.people.len()).sum());
    let end = (other.is_some() || more.is_some())
        .then(|| div().flex().flex_none().gap(px(10.)).children(more).children(other).into_any_element());
    let go = move |_: &ClickEvent, _: &mut Window, cx: &mut App| show_family(date, cx);
    let tile = HomeTile::new("family-schedule", "Family schedule", go);
    let tile = tile.child(tile_name("Family schedule", end, cx)).children(busy_rows);
    Some(tile.children(free.collect::<Vec<_>>()).into_any_element())
}

fn faces(people: &[&Person], most: usize, size: Pixels, cx: &App) -> Stateful<Div> {
    let names = SharedString::from(names(people));
    let faces = people.iter().map(|person| Avatar::new(person.name.clone()).of(person.id)).collect();
    let id = people.first().map(|person| person.id.to_string()).unwrap_or_default();
    let faces =
        div().id(SharedString::from(format!("faces-{id}"))).flex_none().child(tile_faces(faces, most, size, cx));
    faces.tooltip(move |window, cx| Tooltip::new(names.clone()).build(window, cx))
}

fn everyone(size: Pixels) -> Stateful<Div> {
    let sign = div().id("everyone").flex_none().child(Icon::People.size(size).painted());
    sign.tooltip(|window, cx| Tooltip::new("Everyone").build(window, cx))
}

fn names(people: &[&Person]) -> String {
    let first = |person: &&Person| person.name.split_whitespace().next().unwrap_or_default().to_owned();
    people.iter().map(first).collect::<Vec<_>>().join(", ")
}

struct Page<'a> {
    date: Date,
    now: &'a ZonedDateTime,
    scale: Scale,
    row: Pixels,
}

impl Page<'_> {
    /// What these people have on, each thing where it is in the day, with its name.
    fn track(&self, row: &Row, cx: &App) -> Div {
        let lanes = (self.row / high(LINE)).floor().max(1.) as usize;
        let has_time = self.row >= high(TWO_LINES);
        let things = row.plans.iter().map(|plan| {
            let time = letters(&self.time(plan)) * if has_time { 1. } else { 0. };
            // What is over leaves its room to what is still to come.
            let wide = if self.is_over(plan) { 0. } else { letters(&plan.title).max(time) + 12. };
            (span(self.date, &plan.occurrence, self.now.time_zone()), Words { name: wide, with_time: wide })
        });
        let (all, taken) = arrange_within(lanes, &things.collect::<Vec<_>>(), self.scale);
        let mut words = Vec::new();
        let all = all.iter().flat_map(|together| self.together(row, together, taken, &mut words, cx));
        let all: Vec<_> = all.collect();
        div().relative().flex_1().min_w_0().children(self.lines(taken, &words, cx)).children(all)
    }

    /// From the hours up through the row, so that one can see when something is, and where it is now, as in the calendar.
    /// None goes through `words`, each with its lane and from where to where it is.
    fn lines(&self, lanes: usize, words: &[(usize, RangeInclusive<f32>)], cx: &App) -> Vec<Div> {
        let (c, lane) = (&cx.style().colors, self.row / lanes as f32);
        let hours = written(self.scale).map(|(_, at)| (at, c.text.opacity(0.12)));
        let across: Vec<_> = hours.chain(self.now_at().map(|at| (at, c.today))).collect();
        let all = (0..lanes).flat_map(|its| across.iter().map(move |(at, color)| (its, *at, *color)));
        let free = all.filter(|(its, at, _)| !words.iter().any(|(lane, words)| lane == its && words.contains(at)));
        let line =
            |(its, at, color)| div().absolute().top(lane * its as f32).h(lane).left(px(at - 0.5)).w(px(1.)).bg(color);
        free.map(line).collect()
    }

    /// Bars as long as it takes, and the names in them or beside them. `taken` gets where those beside them are.
    fn together(
        &self,
        row: &Row,
        all: &Together,
        lanes: usize,
        taken: &mut Vec<(usize, RangeInclusive<f32>)>,
        cx: &App,
    ) -> Vec<Stateful<Div>> {
        const BESIDE: Pixels = px(5.);
        /// Less of a name than this says nothing.
        const SHORTEST: f32 = 40.;
        let style = cx.style();
        let c = &style.colors;
        let place = all.place;
        let lane = self.row / lanes as f32;
        let top = lane * place.lane as f32;
        let has_time = lanes == 1 && all.bars.len() == 1 && self.row >= high(TWO_LINES);
        let whose = names(&row.people);
        let id = |part: &str, thing: usize| SharedString::from(format!("{part}-{whose}-{thing}"));

        let coming = all.bars.iter().map(|bar| row.plans[bar.thing]).filter(|plan| !self.is_over(plan));
        let coming: Vec<&Plan> = coming.collect();
        let is_within = place.words == Side::Within;
        let has_words = !coming.is_empty() && lane >= high(16.) && (!is_within || place.width >= SHORTEST);
        let has_words = has_words && (!is_within || all.bars.len() == 1);
        let title = coming.iter().map(|plan| plan.title.as_str()).collect::<Vec<_>>().join(", ");
        let time = if has_time { coming.first().map_or(0., |plan| letters(&self.time(plan))) } else { 0. };
        let wide = letters(&title).max(time).min(place.room);
        let words = has_words.then(|| {
            let name = div().font_weight(FontWeight::SEMIBOLD).child(SharedString::from(title));
            let has_wrap = has_time && !is_within && self.row >= high(THREE_LINES);
            let name = if has_wrap { name.line_clamp(2).text_ellipsis() } else { name.truncate() };
            let time = has_time.then(|| div().truncate().opacity(0.8).child(self.time(coming[0])));
            div().flex().flex_col().min_w_0().text_caption(&style).child(name).children(time)
        });
        let (mut within, beside) = if is_within { (words, None) } else { (None, words) };

        let part = lane / all.lanes as f32;
        let height = (part - px(3.)).min(if has_time { high(32.) } else { high(22.) });
        let bars = all.bars.iter().map(|bar| {
            let plan = row.plans[bar.thing];
            let tint = Tint::of(&plan.color, &style);
            let ground = if self.is_over(plan) { c.text.opacity(0.25) } else { tint.plain };
            let words = within.take().map(|words| words.px(px(6.)).text_color(tint.on_plain));
            let shape = div().flex().flex_col().justify_center().w_full().h(height).rounded(px(6.)).overflow_hidden();
            let shape = shape.bg(ground).group_hover("on", |this| this.opacity(0.85)).children(words);
            let place = div().group("on").absolute().left(px(bar.left)).w(px(bar.width)).flex().items_center();
            let place = place.top(top + part * bar.lane as f32).h(part).child(shape);
            let label = format!("{whose}: {}, {}", plan.title, self.time(plan));
            opens(place.id(id("bar", bar.thing)), plan).role(Role::Button).aria_label(label)
        });
        let mut drawn: Vec<_> = bars.collect();
        drawn.extend(beside.map(|words| {
            let is_before = place.words == Side::Before;
            let left =
                if is_before { px(place.left - place.room) - BESIDE } else { px(place.left + place.width) + BESIDE };
            let from = f32::from(left) + if is_before { place.room - wide } else { 0. };
            taken.push((place.lane, from - 2.0..=from + wide + 2.0));
            let words = div()
                .absolute()
                .left(left)
                .top(top)
                .h(lane)
                .w(px(place.room))
                .flex()
                .items_center()
                .child(words.text_color(c.text));
            let words = words.when(is_before, |this| this.justify_end());
            let words = words.id(id("words", all.bars[0].thing));
            // The names of several lead to the day, like the rest of the widget.
            if let [only] = coming[..] { opens(words, only) } else { words }
        }));
        drawn
    }

    fn is_over(&self, plan: &Plan) -> bool {
        plan.occurrence.ends_at <= self.now.timestamp()
    }

    fn time(&self, plan: &Plan) -> String {
        let (from, until) = span(self.date, &plan.occurrence, self.now.time_zone());
        let clock = |at| region().time(self.now.time_zone().to_datetime(at).time());
        let (starts, ends) = (clock(plan.occurrence.starts_at), clock(plan.occurrence.ends_at));
        match (from > 0., until < 24.) {
            (true, true) => format!("{starts}–{ends}"),
            (true, false) => format!("From {starts}"),
            (false, true) => format!("Until {ends}"),
            (false, false) => "All day".into(),
        }
    }

    fn now_at(&self) -> Option<f32> {
        let at = hour_on(self.date, self.now.timestamp(), self.now.time_zone());
        let is_there = (f32::from(self.scale.first)..=f32::from(self.scale.last)).contains(&at);
        (is_there && self.date == self.now.date()).then(|| self.scale.x(at))
    }

    /// The dot at the end of the line where it is now. It is at the hours, because words can be in the way of the line.
    fn mark(&self, cx: &App) -> Option<Div> {
        const DOT: Pixels = px(8.);
        let dot = div().absolute().bottom(-DOT / 2.).size(DOT).rounded_full().bg(cx.style().colors.today);
        Some(dot.left(px(self.now_at()?) - DOT / 2.))
    }
}

/// A click opens the event, and the pointer brings up more about it.
fn opens(this: Stateful<Div>, plan: &Plan) -> Stateful<Div> {
    let it = plan.occurrence.clone();
    this.tooltip(about(plan)).on_click(move |_, window, cx| {
        cx.stop_propagation();
        open_event(it.clone(), window, cx);
    })
}

/// The hours, below where they are in the rows.
fn below(scale: Scale, cx: &App) -> Div {
    const WIDE: Pixels = px(48.);
    let style = cx.style();
    let names = written(scale).map(|(hour, at)| {
        let name = div().absolute().left(px(at) - WIDE / 2.).w(WIDE).text_center().text_caption(&style);
        name.child(region().hour(hour))
    });
    div().relative().flex_none().h(high(HOURS)).children(names.collect::<Vec<_>>())
}
