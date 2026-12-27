//! The widget with the next events. Anybody who walks by can read it, so of what is private it says when that is, but not
//! what.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Div, Entity, Pixels, Role, SharedString, Size, Window, div, px};
use hub_app::go_to;
use hub_ui::{
    ActiveStyle, HomeTile, StyledText, TILE_ROW, high, large_number, tile_more, tile_name, tile_number, wide,
};
use hub_views::calendar::ahead::{Day, Found, Known, ahead, by_day, coming, date};
use jiff::{ZonedDateTime, civil::Date};

use crate::{CALENDAR, layout, page::show_day, person::Everybody, rows::event, words};

/// With this much room, the date has a column of its own beside the events.
const BESIDE: Pixels = px(240.);
/// With this much, the next days are there as well.
const DAYS: Pixels = px(240.);
/// How wide each of several days beside each other is at least, and how many there are at most.
const DAY: Pixels = px(200.);
const MOST_DAYS: usize = 3;
/// How wide the column with the date is, for [`wide`].
const DATE: f32 = 84.;
/// How high the date is above the events of several days, for [`high`].
const HEAD: f32 = 46.;
/// How high the name of a day is, for [`high`], and how far it is from the events of the day before and its own.
const NAME: f32 = 18.;
const ABOVE_NAME: Pixels = px(10.);
const BELOW_NAME: Pixels = px(4.);
/// So much more is above it at most, if there is room left.
const MORE_ABOVE: Pixels = px(6.);

/// What day it is and what comes next, in as much room as there is.
pub fn events_widget(everybody: &Entity<Everybody>, room: Size<Pixels>, cx: &App) -> AnyElement {
    let now = ZonedDateTime::now();
    let known = everybody.read(cx).known();
    let go = |_: &ClickEvent, _: &mut Window, cx: &mut App| go_to(CALENDAR.id, cx);
    let tile = HomeTile::new("upcoming", "Upcoming events", go);
    let inside = room.width - HomeTile::around().width;
    match known {
        None => tile.child(day_and_number(now.date(), cx)),
        Some(known) if room.height > DAYS => {
            let left = room.height - HomeTile::around().height - high(HEAD);
            tile.child(whole_date(now.date(), cx)).children(days(known, &now, left, inside, cx))
        }
        Some(known) if room.width > BESIDE => tile.child(beside(known, &now, room, cx)),
        Some(known) => tile.child(day_and_number(now.date(), cx)).child(next(known, &now, inside, cx)),
    }
    .into_any_element()
}

/// The weekday, and below it the day of the month.
fn day_and_number(today: Date, cx: &App) -> Div {
    tile_number(today.strftime("%A").to_string(), today.day().to_string(), cx)
}

/// The same beside each other, with the month.
fn whole_date(today: Date, cx: &App) -> Div {
    let style = cx.style();
    let words = div()
        .flex()
        .flex_col()
        .child(div().text_strong(&style).child(today.strftime("%A").to_string()))
        .child(div().text_caption(&style).child(today.strftime("%B").to_string()));
    let number = large_number(today.day().to_string(), px(38.), cx);
    div().flex().flex_none().items_center().gap(px(10.)).h(high(HEAD)).child(number).child(words)
}

/// The next event, below the date. What comes after it today is only counted.
fn next(known: &Known, now: &ZonedDateTime, inside: Pixels, cx: &App) -> Div {
    let ahead = ahead(known, now);
    let found = coming(known, &ahead, now, 1);
    let bottom = div().flex().flex_col().flex_1().min_h_0().justify_end();
    let Some(first) = found.into_iter().next() else { return bottom.child(nothing(cx)) };
    let day = date(&first.occurrence, now);
    let others = ahead.iter().filter(|it| date(it, now) == day && !layout::is_bar(it)).count().saturating_sub(1);
    // Without a word it is today, because the date is right above it.
    let said: Vec<String> =
        [(day != now.date()).then(|| words::day(day, now.date())), (others > 0).then(|| format!("{others} more"))]
            .into_iter()
            .flatten()
            .collect();
    // Below the name of the event, and not below its color.
    let said = div().pl(px(16.)).text_caption(&cx.style()).truncate().child(said.join(" · "));
    bottom.child(event(0, first, inside, None, now, cx)).child(said)
}

fn nothing(cx: &App) -> Div {
    div().text_note(&cx.style()).child("No events in the next two months")
}

/// The date at the left, and the next events beside it.
fn beside(known: &Known, now: &ZonedDateTime, room: Size<Pixels>, cx: &App) -> Div {
    const APART: Pixels = px(12.);
    let around = HomeTile::around();
    let most = ((room.height - around.height + px(1.)) / high(TILE_ROW)).floor().max(1.) as usize;
    let ahead = ahead(known, now);
    let found = coming(known, &ahead, now, most);
    let today = now.date();
    let shown = found.iter().filter(|found| date(&found.occurrence, now) == today).count();
    let others = ahead.iter().filter(|it| date(it, now) == today && !layout::is_bar(it)).count();
    let more = tile_more(others.saturating_sub(shown)).filter(|_| shown == most);
    let more = more.map(|more| div().text_caption(&cx.style()).child(more));
    let left = day_and_number(today, cx).w(wide(DATE)).child(div().flex_1());
    let across = room.width - around.width - wide(DATE) - APART;
    let count = ((across / DAY).floor() as usize).min(MOST_DAYS);
    let days = by_day(known, &ahead, now);
    if count > 1 && days.len() > 1 {
        let rows = HomeTile::rows(room);
        let days = days.into_iter().take(count).map(|day| column(day, rows, now, cx));
        let days = div().flex().flex_1().min_w_0().gap(px(24.)).children(days.collect::<Vec<_>>());
        return div().flex().flex_1().min_h_0().gap(APART).child(left).child(days);
    }
    let left = left.children(more);
    let is_empty = found.is_empty();
    let rows = found.into_iter().enumerate().map(|(index, found)| {
        let day = date(&found.occurrence, now);
        event(index, found, across, (day != today).then_some(day), now, cx)
    });
    let rows = div().flex().flex_col().flex_1().min_w_0().children(rows.collect::<Vec<_>>());
    let rows = rows.when(is_empty, |this| this.justify_center().child(nothing(cx)));
    div().flex().flex_1().min_h_0().gap(APART).child(left).child(rows)
}

/// One of several days beside each other.
fn column(Day { date, found }: Day, most: usize, now: &ZonedDateTime, cx: &App) -> Div {
    let name = words::day(date, now.date());
    let head = tile_name(name.clone(), tile_more(found.len().saturating_sub(most)), cx)
        .id(SharedString::from(format!("day-{date}")))
        .role(Role::Button)
        .aria_label(name)
        .hover(|this| this.text_color(cx.style().colors.text))
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            show_day(date, cx);
        });
    let rows = found.into_iter().take(most).enumerate().map(|(index, found)| {
        let row = event(index, found, px(0.), None, now, cx);
        div().id(SharedString::from(format!("of-{date}-{index}"))).child(row)
    });
    div().flex().flex_col().flex_1().min_w_0().child(head).children(rows.collect::<Vec<_>>())
}

/// The next days that have something on, one below the other, in this much room.
fn days(known: &Known, now: &ZonedDateTime, high_left: Pixels, inside: Pixels, cx: &App) -> Vec<AnyElement> {
    let all = by_day(known, &ahead(known, now), now);
    if all.is_empty() {
        return vec![nothing(cx).pt(px(8.)).into_any_element()];
    }
    let (mut left, mut fits) = (high_left, Vec::new());
    for Day { date, mut found } in all {
        // What day it is today is right above it.
        let head = if date == now.date() { px(6.) } else { ABOVE_NAME + high(NAME) + BELOW_NAME };
        let rows = ((left - head + px(1.)) / high(TILE_ROW)).floor();
        if rows < 1. {
            break;
        }
        let more = found.len().saturating_sub(rows as usize);
        found.truncate(rows as usize);
        left -= head + high(TILE_ROW) * found.len() as f32;
        fits.push((date, found, more));
    }
    // What is left goes between the days.
    let names = fits.iter().filter(|(date, ..)| *date != now.date()).count().max(1);
    let above = ABOVE_NAME + (left / names as f32).clamp(px(0.), MORE_ABOVE).floor();
    let day = |(date, found, more): (Date, Vec<Found>, usize)| {
        let is_today = date == now.date();
        let name = (!is_today).then(|| {
            let name = tile_name(words::day(date, now.date()), tile_more(more), cx).mt(above).mb(BELOW_NAME);
            name.id(SharedString::from(format!("{date}"))).hover(|this| this.opacity(0.8)).on_click(move |_, _, cx| {
                cx.stop_propagation();
                show_day(date, cx);
            })
        });
        let rows = found.into_iter().enumerate();
        let rows = rows.map(|(index, found)| event(index, found, inside, None, now, cx));
        let rows = div().id(SharedString::from(format!("of-{date}"))).children(rows.collect::<Vec<_>>());
        let day = div().flex().flex_col().flex_none().children(name).child(rows);
        day.when(is_today, |this| this.pt(px(6.))).into_any_element()
    };
    fits.into_iter().map(day).collect()
}
