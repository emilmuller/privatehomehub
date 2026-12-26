//! Events and tasks as rows of a widget, and the widget with the tasks of a program.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, ElementId, Entity, Pixels, Role, SharedString, Size, Stateful, Window, div, px,
};
use hub_app::go_to_screen;
use hub_client::protocol::{Person, calendar::*};
use hub_ui::{
    ActiveStyle, Avatar, HomeTile, StyledText, TILE_ROW, Tick, high, region, smooth, tile_more, tile_name, tile_words,
};
use hub_views::calendar::ahead::{Found, date, details, done, in_view, near, tasks_of};
use jiff::{Timestamp, ZonedDateTime, civil::Date};
use uuid::Uuid;

use crate::{layout, open_event, person::Everybody, tint::Tint};

/// Without this much room, an event says when it is below its name.
const TIME: Pixels = px(200.);
/// With this much, it has the faces of who is there as well.
const FACES: Pixels = px(280.);

/// One thing that is on, in a row that is this `wide`. It says which `day` that is, if nothing above it does.
pub(crate) fn event(
    index: usize,
    found: Found,
    wide: Pixels,
    day: Option<Date>,
    now: &ZonedDateTime,
    cx: &App,
) -> Stateful<Div> {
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
    let until = (!is_long && done(&occurrence).is_none()).then(|| format!("Until {}", clock(occurrence.ends_at)));
    let place = Some(occurrence.location.clone()).filter(|place| !place.is_empty() && title == occurrence.title);
    let place = place.map(|place| place.lines().next().unwrap_or_default().to_owned());
    let place = place.filter(|_| !is_on);
    let (more, end) = match wide >= TIME {
        true => (day.map(|day| near(day, now.date())).or(place).or(until).unwrap_or_default(), Some(time.clone())),
        false => ([Some(time.clone()), place].into_iter().flatten().collect::<Vec<_>>().join("  ·  "), None),
    };
    let end = end.map(|time| div().flex_none().text_note(&style).child(time));
    div()
        .id(("event", index))
        .role(Role::Link)
        .aria_label(format!("{title}. {time}. {more}"))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(12.))
        .h(high(TILE_ROW))
        .mx(px(-8.))
        .px(px(8.))
        .rounded(px(10.))
        .hover(|this| this.bg(style.colors.subtle_hover))
        .active(|this| this.bg(style.colors.subtle_pressed))
        .on_click(open(&occurrence))
        .child(edge(&color, cx))
        .child(tile_words(title, more, cx))
        .children((wide >= FACES).then(|| faces(&people, 3)).flatten())
        .children(end)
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
    div().flex_none().w(px(4.)).h(px(32.)).rounded_full().bg(Tint::of(color, &cx.style()).plain)
}

fn faces(people: &[Person], most: usize) -> Option<Div> {
    let face = |person: &Person| Avatar::new(person.name.clone()).of(person.id).size(px(22.));
    let faces: Vec<_> = people.iter().take(most).map(face).collect();
    (!faces.is_empty()).then(|| div().flex().flex_none().gap(px(3.)).children(faces))
}

/// What is left to do of what this screen puts into the calendar, such as the chores. None if it has nothing there, and
/// then the screen says itself what is on it.
pub fn to_do(
    everybody: &Entity<Everybody>,
    screen: Uuid,
    name: &str,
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
    let is_ticked = |it: &Occurrence| everybody.read(cx).is_just_ticked(it);
    let shown = in_view(&all, HomeTile::rows(room), is_ticked);
    let between = HomeTile::between(shown.iter().filter(|is_shown| **is_shown).count(), room);
    let rows = all.iter().zip(&shown).map(|(it, is_shown)| {
        let row = task(details(known, (*it).clone()).covered(), everybody, &now, cx);
        smooth(SharedString::from(format!("{} {}", it.starts_at, it.title)))
            .in_gap(between)
            .folded(!is_shown)
            .child(row)
    });
    let shown = all.iter().zip(&shown).filter(|(it, is_shown)| **is_shown && done(it) == Some(false)).count();
    let rows = div().flex().flex_col().gap(between).children(rows.collect::<Vec<_>>());
    let go = move |_: &ClickEvent, _: &mut Window, cx: &mut App| go_to_screen(screen, cx);
    let tile = HomeTile::new("to-do", name.to_owned(), go);
    let more = tile_more(left.saturating_sub(shown));
    Some(tile.child(tile_name(name.to_owned(), more, cx)).child(rows).into_any_element())
}

fn task(found: Found, everybody: &Entity<Everybody>, now: &ZonedDateTime, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let Found { occurrence, title, .. } = found;
    let is_done = done(&occurrence) == Some(true);
    let day = near(date(&occurrence, now), now.date());
    let id: ElementId = SharedString::from(format!("task-{}-{}", occurrence.starts_at, occurrence.title)).into();
    let mark = Tick::new(id, if is_done { "Mark as not done" } else { "Mark as done" }, is_done).size(px(18.)).colors(
        c.text.opacity(0.7),
        c.accent,
        c.on_accent,
    );
    let mark = match occurrence.check.is_some() {
        true => {
            let everybody = everybody.clone();
            mark.on_change(move |_, _, cx| everybody.update(cx, |everybody, cx| everybody.tick(&occurrence, cx)))
        }
        false => mark,
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.))
        .h(high(TILE_ROW))
        .child(mark)
        .child(tile_words(title, day, cx).when(is_done, |this| this.opacity(0.6)))
}
