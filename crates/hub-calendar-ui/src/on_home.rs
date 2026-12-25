//! The next events on Home, in as much room as there is for them. Anybody in the room can read it, so of what is private
//! it says when that is, but not what.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Div, Entity, FontWeight, Pixels, SharedString, Window, div, px};
use hub_app::go_to;
use hub_client::protocol::{calendar::*, front::HomeSize};
use hub_ui::{ActiveStyle, StyledText, Tile, high, region, sign, tile_words};
use jiff::{Timestamp, ZonedDateTime, civil::Date};

use crate::{
    CALENDAR, layout,
    next::{self, Found, Known, details, line},
    open_event,
    page::show_day,
    person::Everybody,
    tint::Tint,
    words,
};

/// So many with two lines each.
const LINES: usize = 3;
/// What is further away than this only counts if there is nothing else.
const SOON: i32 = 7;
/// Days beside each other: how wide one of them is at least, how many there are, and how much of each.
const DAY: Pixels = px(230.);
const DAYS: usize = 5;
const OF_A_DAY: usize = 4;

/// None until they are known. `width` is how much room there is.
pub fn upcoming(everybody: &Entity<Everybody>, size: HomeSize, width: Pixels, cx: &App) -> Option<AnyElement> {
    let known = everybody.read(cx).known()?;
    let now = ZonedDateTime::now();
    if size == HomeSize::Large {
        let days = days(known, &now, (width / DAY).floor() as usize);
        if days.len() > 1 {
            return Some(beside(days, &now, cx));
        }
    }
    let most = if size == HomeSize::Small { 1 } else { LINES };
    let found = coming(known, &now, most);
    if found.is_empty() {
        let go = |_: &ClickEvent, _: &mut Window, cx: &mut App| go_to(CALENDAR.id, cx);
        let icon = sign(CALENDAR.icon.size(px(24.)).painted(), cx);
        let words = tile_words(icon, "No events", "You have no events in the next two months", cx);
        return Some(Tile::new("no-events", "No events", go).child(words).into_any_element());
    }
    // Among others below it, the next one stands out. Alone it looks like everything else on the page.
    let stands_out = found.len() > 1;
    let lines =
        found.into_iter().enumerate().map(|(index, found)| line(index, stands_out && index == 0, found, &now, cx));
    Some(div().flex().flex_col().children(lines.collect::<Vec<_>>()).into_any_element())
}

/// What is on now or comes next, the first thing first. Things that take whole days only count if there is nothing else.
fn coming(known: &Known, now: &ZonedDateTime, most: usize) -> Vec<Found> {
    let mut ahead: Vec<&Occurrence> =
        known.occurrences.iter().filter(|it| next::is_ahead(it, now.timestamp())).collect();
    ahead.sort_by_key(|it| (layout::is_bar(it), it.starts_at));
    let soon = now.timestamp() + jiff::SignedDuration::from_hours(24 * i64::from(SOON));
    let near = ahead.iter().filter(|it| it.starts_at < soon).count();
    ahead.into_iter().take(most.min(near.max(1))).map(|it| details(known, it.clone()).covered()).collect()
}

struct Day {
    date: Date,
    /// Those with a time first.
    found: Vec<Found>,
}

/// The next days that have something on.
fn days(known: &Known, now: &ZonedDateTime, most: usize) -> Vec<Day> {
    let mut days: Vec<Day> = Vec::new();
    let mut ahead: Vec<&Occurrence> =
        known.occurrences.iter().filter(|it| next::is_ahead(it, now.timestamp())).collect();
    ahead.sort_by_key(|it| it.starts_at);
    for it in ahead {
        // What began days ago and goes on is a part of today.
        let date = now.time_zone().to_datetime(it.starts_at).date().max(now.date());
        let found = details(known, it.clone()).covered();
        match days.iter_mut().find(|day| day.date == date) {
            Some(day) => day.found.push(found),
            None => days.push(Day { date, found: vec![found] }),
        }
    }
    days.sort_by_key(|day| day.date);
    days.truncate(most.clamp(1, DAYS));
    days.iter_mut()
        .for_each(|day| day.found.sort_by_key(|it| (layout::is_bar(&it.occurrence), it.occurrence.starts_at)));
    days
}

fn beside(days: Vec<Day>, now: &ZonedDateTime, cx: &App) -> AnyElement {
    let days = days.into_iter().map(|day| column(day, now, cx));
    div().flex().gap(px(16.)).children(days.collect::<Vec<_>>()).into_any_element()
}

fn column(Day { date, found }: Day, now: &ZonedDateTime, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let name = words::day(date, now.date());
    let is_near = (date - now.date()).get_days() < 2;
    let exact = is_near.then(|| date.strftime("%A %-d").to_string());
    let more = found.len().saturating_sub(OF_A_DAY);
    let head = div()
        .id(SharedString::from(format!("day-{date}")))
        .role(gpui_kit::Role::Button)
        .aria_label(name.clone())
        .flex()
        .items_baseline()
        .gap(px(8.))
        .px(px(12.))
        .py(px(4.))
        .rounded(style.metrics.control_radius)
        .hover(|this| this.bg(c.subtle_hover))
        .active(|this| this.bg(c.subtle_pressed))
        .on_click(move |_, _, cx| show_day(date, cx))
        .child(div().flex_none().text_body(&style).font_weight(FontWeight::SEMIBOLD).child(name))
        .children(
            exact
                .map(|exact| div().min_w_0().truncate().text_caption(&style).text_color(c.text_secondary).child(exact)),
        );
    let rows = found.into_iter().take(OF_A_DAY).enumerate().map(|(index, found)| row(date, index, found, now, cx));
    div().flex().flex_col().flex_1().min_w_0().max_w(DAY * 1.6).child(head).children(rows.collect::<Vec<_>>()).when(
        more > 0,
        |this| {
            let more = format!("{more} more");
            this.child(div().px(px(12.)).py(px(4.)).text_caption(&style).text_color(c.text_secondary).child(more))
        },
    )
}

/// One thing in a single line, with the time first, so that the times are below each other.
fn row(date: Date, index: usize, found: Found, now: &ZonedDateTime, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    let c = &style.colors;
    let Found { occurrence, title, color, .. } = found;
    let starts = now.time_zone().to_datetime(occurrence.starts_at);
    let time = match () {
        () if layout::is_bar(&occurrence) => "All day".to_owned(),
        () if is_on(&occurrence, now.timestamp()) => "Now".to_owned(),
        () => region().time(starts.time()),
    };
    let label = format!("{title}. {time}");
    let go = move |_: &ClickEvent, window: &mut Window, cx: &mut App| open_event(occurrence.clone(), window, cx);
    div()
        .id(SharedString::from(format!("{date}-{index}")))
        .role(gpui_kit::Role::Link)
        .aria_label(label)
        .flex()
        .items_center()
        .gap(px(8.))
        .h(high(30.))
        .px(px(12.))
        .rounded(style.metrics.control_radius)
        .hover(|this| this.bg(c.subtle_hover))
        .active(|this| this.bg(c.subtle_pressed))
        .on_click(go)
        .child(div().flex_none().w(px(3.)).h(px(14.)).rounded_full().bg(Tint::of(&color, &style).solid))
        .child(div().flex_none().w(px(46.)).text_caption(&style).text_color(c.text_secondary).child(time))
        .child(div().flex_1().min_w_0().truncate().text_body(&style).child(title))
}

fn is_on(occurrence: &Occurrence, now: Timestamp) -> bool {
    occurrence.starts_at <= now && now < occurrence.ends_at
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
            named("Trip", "2027-01-22T09:20:00Z", "2027-01-22T10:00:00Z"),
        ];
        Known { occurrences, calendars: vec![], people: vec![] }
    }

    fn now() -> ZonedDateTime {
        "2026-12-22T09:00:00Z".parse::<Timestamp>().unwrap().to_zoned_datetime(TimeZone::UTC)
    }

    #[test]
    fn what_is_far_away_waits() {
        let titles = |most| coming(&known(), &now(), most).into_iter().map(|found| found.title).collect::<Vec<_>>();
        assert_eq!(titles(1), ["Dentist"]);
        assert_eq!(titles(3), ["Dentist", "Football"]);
    }

    #[test]
    fn days_without_anything_are_left_out() {
        let days = days(&known(), &now(), 9);
        let seen: Vec<(String, usize)> = days.iter().map(|day| (day.date.to_string(), day.found.len())).collect();
        assert_eq!(seen, [("2026-12-22".into(), 1), ("2026-12-24".into(), 1), ("2027-01-22".into(), 1)]);
    }
}
