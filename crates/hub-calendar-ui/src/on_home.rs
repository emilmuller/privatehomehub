//! The next events on Home, in as much room as there is for them. Anybody in the room can read it, so of what is private
//! it says when that is, but not what.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, ElementId, Entity, FontWeight, Pixels, Role, SharedString, Size, Stateful,
    Window, div, px,
};
use hub_app::{go_to, go_to_screen};
use hub_client::protocol::{Person, calendar::*};
use hub_ui::{
    ActiveStyle, Avatar, HomeTile, Icon, StyledText, TILE_NAME, high, motion::Fades, region, sign, tile_message,
    tile_name, wide,
};
use jiff::{Timestamp, ZonedDateTime, civil::Date};
use uuid::Uuid;

use crate::{
    CALENDAR, layout,
    next::{self, Found, Known, details},
    open_event,
    page::show_day,
    person::Everybody,
    tasks::{done, screen_of},
    tint::Tint,
    words,
};

/// How high an event is, and something to do.
const EVENT: f32 = 39.;
const TASK: f32 = 31.;
/// What is further away than this only counts if there is nothing else.
const SOON: i32 = 7;
/// Days beside each other: how wide one of them is at least, and how many there are.
const DAY: Pixels = px(215.);
const DAYS: usize = 5;

/// What else is on Home.
pub struct Beside {
    /// The day that matters now, and that day as a line. Without one, somebody can see it elsewhere.
    pub line: Option<(Date, AnyElement)>,
    /// Whether there is a list of what is to do.
    pub has_tasks: bool,
}

/// The next events, in as much room as there is. None until they are known.
pub fn upcoming(everybody: &Entity<Everybody>, beside: Beside, room: Size<Pixels>, cx: &App) -> Option<AnyElement> {
    let known = everybody.read(cx).known()?;
    let now = ZonedDateTime::now();
    let inside = HomeTile::inside(room);
    let is_tall = HomeTile::is_tall(room);
    let ahead = ahead(known, &now, beside.has_tasks);
    let days = by_day(known, &ahead, &now);
    let across = ((inside.width / DAY).floor() as usize).min(DAYS);
    if is_tall && across > 1 && days.len() > 1 && beside.line.is_none() {
        let most = lines(inside.height - TILE_NAME, high(EVENT));
        let days = days.into_iter().take(across).enumerate();
        let days = days.map(|(index, day)| column(day, index == 0, most, &now, cx));
        let days = div().flex().gap(px(20.)).children(days.collect::<Vec<_>>());
        return Some(tile("Upcoming events", now.date()).child(days).into_any_element());
    }
    let most = if is_tall { usize::MAX } else { lines(inside.height, high(EVENT) - px(3.)) };
    let most = if inside.width < px(300.) && !is_tall { 1 } else { most };
    let found = coming(known, &ahead, &now, most);
    let Some(first) = found.first().map(|found| date(&found.occurrence, &now)) else {
        let icon = sign(CALENDAR.icon.size(px(24.)).painted(), cx);
        let words = tile_message(icon, "No events", "You have no events in the next two months", room, cx);
        return Some(tile("No events", now.date()).child(words).into_any_element());
    };
    if !is_tall {
        let is_alone = found.len() == 1;
        let rows = found.into_iter().enumerate().map(|(index, found)| match is_alone {
            true => alone(found, &now, cx).into_any_element(),
            false => event(index, found, first, &now, cx).into_any_element(),
        });
        let rows = div().size_full().flex().flex_col().justify_center().children(rows.collect::<Vec<_>>());
        return Some(tile("Upcoming events", first).child(rows).into_any_element());
    }
    let line = beside.line.filter(|(day, _)| *day == first && inside.width >= px(300.)).map(|(_, line)| line);
    let above = TILE_NAME + px(8.) + if line.is_some() { LINE + px(6.) } else { px(0.) };
    let most = lines(inside.height - above, high(EVENT));
    let left = found.iter().filter(|found| date(&found.occurrence, &now) == first).count().saturating_sub(most);
    let style = cx.style();
    let more = (left > 0).then(|| {
        let words = div().flex_none().text_caption(&style).child(format!("{left} more"));
        words.into_any_element()
    });
    let rows = found.into_iter().take(most).enumerate().map(|(index, found)| event(index, found, first, &now, cx));
    let rows: Vec<_> = rows.collect();
    Some(
        tile("Upcoming events", first)
            .child(tile_name(CALENDAR.icon, words::day(first, now.date()), more, cx))
            .children(line.map(|line| div().flex_none().h(LINE).mb(px(6.)).child(line)))
            .child(div().flex().flex_col().children(rows))
            .into_any_element(),
    )
}

/// How high the day is as a line, with the hours below it.
pub const LINE: Pixels = px(32.);

/// All of it leads to this day in the calendar.
fn tile(name: &'static str, day: Date) -> HomeTile {
    let go = move |_: &ClickEvent, _: &mut Window, cx: &mut App| match day == ZonedDateTime::now().date() {
        true => go_to(CALENDAR.id, cx),
        false => show_day(day, cx),
    };
    HomeTile::new("upcoming", name, go)
}

/// How many of them fit below each other.
fn lines(room: Pixels, line: Pixels) -> usize {
    ((room + px(1.)) / line).floor().max(1.) as usize
}

/// The day it is on. What began days ago and goes on is a part of today.
fn date(occurrence: &Occurrence, now: &ZonedDateTime) -> Date {
    now.time_zone().to_datetime(occurrence.starts_at).date().max(now.date())
}

/// What is on now or comes, the first thing first. Things that take whole days are the last of their day.
fn ahead<'a>(known: &'a Known, now: &ZonedDateTime, without_tasks: bool) -> Vec<&'a Occurrence> {
    let counts = |it: &&Occurrence| next::is_ahead(it, now.timestamp()) && !(without_tasks && done(it).is_some());
    let mut ahead: Vec<&Occurrence> = known.occurrences.iter().filter(counts).collect();
    ahead.sort_by_key(|it| (date(it, now), layout::is_bar(it), it.starts_at));
    ahead
}

/// The next ones of these. Those that take whole days only count if there is nothing else.
fn coming(known: &Known, ahead: &[&Occurrence], now: &ZonedDateTime, most: usize) -> Vec<Found> {
    let soon = words::days_after(now.date(), SOON);
    let near: Vec<_> = ahead.iter().filter(|it| date(it, now) < soon).collect();
    let is_timed = |it: &&&&Occurrence| !layout::is_bar(it);
    let timed: Vec<_> = near.iter().copied().filter(|it| is_timed(&it)).collect();
    let wanted = match (timed.is_empty(), near.is_empty()) {
        (false, _) => timed,
        (true, false) => near,
        (true, true) => ahead.iter().take(1).collect(),
    };
    wanted.into_iter().take(most).map(|it| details(known, (*it).clone()).covered()).collect()
}

struct Day {
    date: Date,
    found: Vec<Found>,
}

/// The next days that have something on.
fn by_day(known: &Known, ahead: &[&Occurrence], now: &ZonedDateTime) -> Vec<Day> {
    let mut days: Vec<Day> = Vec::new();
    for it in ahead {
        let (date, found) = (date(it, now), details(known, (*it).clone()).covered());
        match days.last_mut().filter(|day| day.date == date) {
            Some(day) => day.found.push(found),
            None => days.push(Day { date, found: vec![found] }),
        }
    }
    days
}

fn column(Day { date, found }: Day, is_first: bool, most: usize, now: &ZonedDateTime, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let name = words::day(date, now.date());
    let left = found.len().saturating_sub(most);
    let head = div()
        .id(SharedString::from(format!("day-{date}")))
        .role(Role::Button)
        .aria_label(name.clone())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .h(TILE_NAME)
        .mb(px(6.))
        .text_color(c.text_secondary)
        .hover(|this| this.text_color(c.text))
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            show_day(date, cx);
        })
        .when(is_first, |this| this.child(CALENDAR.icon.size(px(18.)).painted()))
        .child(div().flex_none().letters(style.metrics.body).font_weight(FontWeight::SEMIBOLD).child(name))
        .when(left > 0, |this| this.child(div().text_caption(&style).child(format!("{left} more"))));
    let rows = found.into_iter().take(most).enumerate().map(|(index, found)| {
        let row = event(index, found, date, now, cx);
        div().id(SharedString::from(format!("of-{date}-{index}"))).child(row)
    });
    div().flex().flex_col().flex_1().min_w_0().child(head).children(rows.collect::<Vec<_>>())
}

/// One thing that is on. `day` is the one that all of them are about, so only what is on another day says when that is.
fn event(index: usize, found: Found, day: Date, now: &ZonedDateTime, cx: &App) -> Stateful<Div> {
    let style = cx.style();
    let Found { occurrence, title, color, people, .. } = found;
    let clock = |at: Timestamp| region().time(now.time_zone().to_datetime(at).time());
    let is_long = layout::is_bar(&occurrence);
    let is_on = !is_long && occurrence.starts_at <= now.timestamp();
    let time = match () {
        () if is_long => "All day".to_owned(),
        () if is_on => "Now".to_owned(),
        () => clock(occurrence.starts_at),
    };
    let its_day = date(&occurrence, now);
    let other_day = (its_day != day).then(|| words::day(its_day, now.date()));
    let until = (!is_long && done(&occurrence).is_none()).then(|| format!("Until {}", clock(occurrence.ends_at)));
    let place = Some(occurrence.location.clone()).filter(|place| !place.is_empty() && title == occurrence.title);
    let place = place.map(|place| place.lines().next().unwrap_or_default().to_owned());
    let more = [other_day, place].into_iter().flatten().collect::<Vec<_>>().join("  ·  ");
    let more = if more.is_empty() || is_on { until.unwrap_or(more) } else { more };
    let label = format!("{title}. {time}. {more}");
    div()
        .id(("event", index))
        .role(Role::Link)
        .aria_label(label)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.))
        .h(high(EVENT) - px(3.))
        .mb(px(3.))
        .mx(px(-8.))
        .px(px(8.))
        .rounded(px(10.))
        .hover(|this| this.bg(style.colors.subtle_hover))
        .active(|this| this.bg(style.colors.subtle_pressed))
        .on_click(open(&occurrence))
        .child(edge(&color, cx))
        .child(div().flex_none().w(wide(44.)).text_caption(&style).child(time))
        .child(two(title, more, cx))
        .children(faces(&people, 3))
}

/// The only one, in the middle of its tile. It says when that is in words.
fn alone(found: Found, now: &ZonedDateTime, cx: &App) -> Stateful<Div> {
    let Found { occurrence, title, color, people, .. } = found;
    let when = words::capital(&next::when(&occurrence, now.timestamp(), now.time_zone()));
    div()
        .id("event")
        .role(Role::Link)
        .aria_label(format!("{title}. {when}"))
        .flex()
        .items_center()
        .gap(px(12.))
        .on_click(open(&occurrence))
        .child(edge(&color, cx).h(px(38.)))
        .child(two(title, when, cx))
        .children(faces(&people, 2))
}

fn open(occurrence: &Occurrence) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let it = occurrence.clone();
    move |_, window, cx| {
        cx.stop_propagation();
        open_event(it.clone(), window, cx);
    }
}

/// In the color of its calendar.
fn edge(color: &str, cx: &App) -> Div {
    div().flex_none().w(px(4.)).h(px(28.)).rounded_full().bg(Tint::of(color, &cx.style()).solid)
}

fn two(title: String, more: String, cx: &App) -> Div {
    let style = cx.style();
    let title = div().truncate().text_strong(&style).line_height(px(18.) * style.metrics.text).child(title);
    let more = (!more.is_empty())
        .then(|| div().truncate().text_caption(&style).line_height(px(16.) * style.metrics.text).child(more));
    div().flex_1().min_w_0().child(title).children(more)
}

fn faces(people: &[Person], most: usize) -> Option<Div> {
    let face = |person: &Person| Avatar::new(person.name.clone()).of(person.id).size(px(22.));
    let faces: Vec<_> = people.iter().take(most).map(face).collect();
    (!faces.is_empty()).then(|| div().flex().flex_none().gap(px(3.)).children(faces))
}

/// Whether [`to_do`] has something to show for this screen.
pub fn has_tasks(everybody: &Entity<Everybody>, screen: Uuid, cx: &App) -> bool {
    let known = everybody.read(cx).known();
    known.is_some_and(|known| tasks_of(known, screen, &ZonedDateTime::now()).iter().any(|it| done(it) == Some(false)))
}

/// What there is to do on this screen in the next days, and what was done today. That stays until tomorrow, so that
/// nothing jumps under the pointer. What repeats counts once.
fn tasks_of<'a>(known: &'a Known, screen: Uuid, now: &ZonedDateTime) -> Vec<&'a Occurrence> {
    let is_its = |it: &Occurrence| {
        known.calendars.iter().any(|calendar| calendar.id == it.calendar && screen_of(calendar) == Some(screen))
    };
    let soon = words::days_after(now.date(), SOON);
    let mut seen = Vec::new();
    let mut all: Vec<&Occurrence> = known.occurrences.iter().filter(|it| done(it).is_some() && is_its(it)).collect();
    all.sort_by_key(|it| it.starts_at);
    all.retain(|it| {
        let (day, is_done) = (date(it, now), done(it) == Some(true));
        let is_new = !seen.contains(&(it.event, &it.title));
        let counts = is_new && day < soon && (!is_done || day == now.date());
        counts.then(|| seen.push((it.event, &it.title))).is_some()
    });
    all
}

/// What is left to do of what this screen puts into the calendar, such as the chores. None if it has nothing there, and
/// then the screen says itself what is on it.
pub fn to_do(
    everybody: &Entity<Everybody>,
    screen: Uuid,
    (icon, name): (Icon, &str),
    room: Size<Pixels>,
    cx: &App,
) -> Option<AnyElement> {
    let known = everybody.read(cx).known()?;
    let now = ZonedDateTime::now();
    let all = tasks_of(known, screen, &now);
    let left = all.iter().filter(|it| done(it) == Some(false)).count();
    if left == 0 {
        return None;
    }
    let inside = HomeTile::inside(room);
    let is_tall = HomeTile::is_tall(room);
    let above = if is_tall { TILE_NAME + px(8.) } else { px(0.) };
    let most = lines(inside.height - above, high(TASK));
    let style = cx.style();
    let more = left.saturating_sub(most);
    let more = (more > 0).then(|| {
        let words = div().flex_none().text_caption(&style).child(format!("{more} more"));
        words.into_any_element()
    });
    let rows = all.into_iter().take(most).enumerate();
    let rows = rows.map(|(index, it)| task(index, details(known, it.clone()).covered(), everybody, &now, cx));
    let rows = div().flex().flex_col().children(rows.collect::<Vec<_>>());
    let go = move |_: &ClickEvent, _: &mut Window, cx: &mut App| go_to_screen(screen, cx);
    let tile = HomeTile::new("to-do", name.to_owned(), go);
    Some(match is_tall {
        true => tile.child(tile_name(icon, name.to_owned(), more, cx)).child(rows).into_any_element(),
        false => tile.child(rows.size_full().justify_center()).into_any_element(),
    })
}

fn task(index: usize, found: Found, everybody: &Entity<Everybody>, now: &ZonedDateTime, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let Found { occurrence, title, .. } = found;
    let is_done = done(&occurrence) == Some(true);
    let day = date(&occurrence, now);
    let day = (day != now.date()).then(|| words::day(day, now.date()));
    let id: ElementId = SharedString::from(format!("task-{index}-{}", occurrence.title)).into();
    let mark = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .relative()
        .size(px(18.))
        .rounded_full()
        .border(px(1.5))
        .border_color(c.text.opacity(0.7))
        .child(
            div()
                .absolute()
                .inset(px(-1.5))
                .rounded_full()
                .bg(c.accent)
                .text_color(c.on_accent)
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::Check.size(px(13.)).text_color(c.on_accent))
                .shown("done", is_done),
        );
    let tick = {
        let (everybody, it) = (everybody.clone(), occurrence.clone());
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            cx.stop_propagation();
            everybody.update(cx, |everybody, cx| everybody.tick(&it, cx));
        }
    };
    let can = occurrence.check.is_some();
    let mark = div()
        .id(id)
        .role(Role::CheckBox)
        .aria_label(if is_done { "Mark as not done" } else { "Mark as done" })
        .flex_none()
        // Easier to hit than it looks.
        .p(px(6.))
        .m(px(-6.))
        .rounded_full()
        .when(can, |this| this.hover(|this| this.bg(c.subtle_hover)).on_click(tick))
        .child(mark);
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.))
        .h(high(TASK))
        .child(mark)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_body(&style)
                .when(is_done, |this| this.line_through().text_color(c.text_secondary))
                .child(title),
        )
        .children(day.map(|day| div().flex_none().text_caption(&style).child(day)))
}

#[cfg(test)]
mod tests {
    use jiff::tz::TimeZone;

    use super::*;
    use crate::next::tests::event;

    fn known() -> Known {
        let named = |title: &str, start: &str, end: &str| Occurrence { title: title.into(), ..event(start, end) };
        let occurrences = vec![
            named("Breakfast", "2026-12-22T07:00:00Z", "2026-12-22T08:00:00Z"),
            named("Football", "2026-12-24T15:00:00Z", "2026-12-24T16:00:00Z"),
            named("Dentist", "2026-12-22T09:20:00Z", "2026-12-22T10:00:00Z"),
            Occurrence {
                look: Look::Task { done: false },
                ..named("Chore", "2026-12-23T09:20:00Z", "2026-12-23T10:00:00Z")
            },
            named("Trip", "2027-01-22T09:20:00Z", "2027-01-22T10:00:00Z"),
        ];
        Known { occurrences, calendars: vec![], people: vec![] }
    }

    fn now() -> ZonedDateTime {
        "2026-12-22T09:00:00Z".parse::<Timestamp>().unwrap().to_zoned_datetime(TimeZone::UTC)
    }

    #[test]
    fn what_is_far_away_waits() {
        let known = known();
        let titles = |most, without_tasks| {
            let found = coming(&known, &ahead(&known, &now(), without_tasks), &now(), most);
            found.into_iter().map(|found| found.title).collect::<Vec<_>>()
        };
        assert_eq!(titles(1, false), ["Dentist"]);
        assert_eq!(titles(9, false), ["Dentist", "Chore", "Football"]);
        assert_eq!(titles(9, true), ["Dentist", "Football"], "there is a list for the others");
    }

    #[test]
    fn days_without_anything_are_left_out() {
        let known = known();
        let days = by_day(&known, &ahead(&known, &now(), true), &now());
        let seen: Vec<(String, usize)> = days.iter().map(|day| (day.date.to_string(), day.found.len())).collect();
        assert_eq!(seen, [("2026-12-22".into(), 1), ("2026-12-24".into(), 1), ("2027-01-22".into(), 1)]);
    }
}
