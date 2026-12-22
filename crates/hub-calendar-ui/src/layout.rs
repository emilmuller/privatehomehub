//! Works out where events go. Nothing here draws, so all of it can be tested.

use hub_protocol::calendar::{Occurrence, When};
use jiff::{
    ToSpan,
    civil::{Date, Weekday},
    tz::TimeZone,
};

/// The days an occurrence touches, the last one included.
pub fn days(occurrence: &Occurrence, zone: &TimeZone) -> (Date, Date) {
    match occurrence.when {
        When::Days { first, last } => (first, last),
        When::Times { .. } => {
            let start = zone.to_datetime(occurrence.starts_at);
            let end = zone.to_datetime(occurrence.ends_at);
            // Something until midnight is not on the next day.
            let ends_at_midnight = end.time() == jiff::civil::Time::midnight();
            let last = if ends_at_midnight { end.date().saturating_sub(1.day()) } else { end.date() };
            (start.date(), last.max(start.date()))
        }
    }
}

/// Whether it belongs above the hours: whole days, and anything of a day or longer.
pub fn is_bar(occurrence: &Occurrence) -> bool {
    matches!(occurrence.when, When::Days { .. })
        || occurrence.ends_at.duration_since(occurrence.starts_at).as_hours() >= 24
}

/// The first day of the week that `day` is in.
pub fn week_start(day: Date, first: Weekday) -> Date {
    day.saturating_sub(i64::from(day.weekday().since(first)).days())
}

/// The weeks to show for a month, by their first days. Always whole weeks, and only those the month is in.
pub fn month_weeks(month: Date, first: Weekday) -> Vec<Date> {
    let last = month.last_of_month();
    let start = week_start(month.first_of_month(), first);
    (0..6).map(|week| start.saturating_add(week.weeks())).take_while(|week| *week <= last).collect()
}

/// Something drawn across the days of one week.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bar {
    /// Which occurrence.
    pub index: usize,
    /// How far down, counted from 0.
    pub lane: usize,
    /// The first and last column it covers, from 0 to one less than the number of days.
    pub from: usize,
    pub to: usize,
    /// It began before this week, or goes on after it.
    pub continues_before: bool,
    pub continues_after: bool,
}

/// Puts occurrences below each other so that none overlap. `count` is how many days are shown. The first ones get the
/// highest place, so occurrences that are more important or longer should come first.
pub fn bars<'a>(
    occurrences: impl IntoIterator<Item = (usize, &'a Occurrence)>,
    start: Date,
    count: usize,
    zone: &TimeZone,
) -> Vec<Bar> {
    let column = |day: Date| (day - start).get_days();
    let mut taken: Vec<Vec<bool>> = Vec::new();
    let mut bars = Vec::new();
    for (index, occurrence) in occurrences {
        let (first, last) = days(occurrence, zone);
        let (first, last) = (column(first), column(last));
        if last < 0 || first >= count as i32 {
            continue;
        }
        let (from, to) = (first.max(0) as usize, (last as usize).min(count - 1));
        let lane = (0..).find(|&lane| taken.get(lane).is_none_or(|days: &Vec<bool>| !days[from..=to].contains(&true)));
        let lane = lane.unwrap_or_default();
        if lane == taken.len() {
            taken.push(vec![false; count]);
        }
        taken[lane][from..=to].fill(true);
        bars.push(Bar { index, lane, from, to, continues_before: first < 0, continues_after: last >= count as i32 });
    }
    bars
}

/// Something drawn between the hours of one day. Everything is a fraction of the day's height or width.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    /// Which occurrence.
    pub index: usize,
    pub top: f32,
    pub height: f32,
    pub left: f32,
    pub width: f32,
}

/// Shorter events are drawn as if they took this long, because nobody could read or hit them otherwise.
const SHORTEST: f32 = 20.0 / MINUTES;
const MINUTES: f32 = 24.0 * 60.0;

/// Puts what overlaps next to each other, and lets everything grow into the space that is left on its right.
///
/// Positions follow what clocks show, so on the two days a year when clocks change, 9 o'clock is where it always is.
pub fn blocks<'a>(
    occurrences: impl IntoIterator<Item = (usize, &'a Occurrence)>,
    day: Date,
    zone: &TimeZone,
) -> Vec<Block> {
    let mut found: Vec<(usize, f32, f32)> = Vec::new();
    for (index, occurrence) in occurrences {
        let (first, last) = days(occurrence, zone);
        if is_bar(occurrence) || day < first || day > last {
            continue;
        }
        let place = |moment, otherwise: f32| {
            let shown = zone.to_datetime(moment);
            if shown.date() != day {
                return otherwise;
            }
            (f32::from(shown.hour()) * 60.0 + f32::from(shown.minute())) / MINUTES
        };
        let top = place(occurrence.starts_at, 0.0).min(1.0 - SHORTEST);
        let bottom = place(occurrence.ends_at, 1.0).max(top + SHORTEST);
        found.push((index, top, bottom));
    }
    found.sort_by(|a, b| a.1.total_cmp(&b.1).then(b.2.total_cmp(&a.2)));

    let mut blocks = Vec::new();
    let mut rest = &found[..];
    while !rest.is_empty() {
        // Everything that overlaps, directly or through others, shares the width.
        let mut end = rest[0].2;
        let size = 1 + rest[1..]
            .iter()
            .take_while(|(_, top, bottom)| {
                let joins = *top < end;
                end = end.max(if joins { *bottom } else { end });
                joins
            })
            .count();
        let group;
        (group, rest) = rest.split_at(size);
        side_by_side(group, &mut blocks);
    }
    blocks
}

fn side_by_side(group: &[(usize, f32, f32)], blocks: &mut Vec<Block>) {
    let mut columns: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut places = Vec::new();
    for &(_, top, bottom) in group {
        let free = columns.iter().position(|column| column.last().is_none_or(|(_, end)| *end <= top));
        let column = free.unwrap_or(columns.len());
        if column == columns.len() {
            columns.push(Vec::new());
        }
        columns[column].push((top, bottom));
        places.push(column);
    }
    let width = 1.0 / columns.len() as f32;
    for (&(index, top, bottom), column) in group.iter().zip(places) {
        let is_free = |other: &&Vec<(f32, f32)>| other.iter().all(|(from, to)| *to <= top || *from >= bottom);
        let wide = 1 + columns[column + 1..].iter().take_while(is_free).count();
        blocks.push(Block {
            index,
            top,
            height: bottom - top,
            left: column as f32 * width,
            width: wide as f32 * width,
        });
    }
}
