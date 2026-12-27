//! Works out where events go. Nothing here draws, so all of it can be tested.
//!
//! [`ahead`] is what comes next, [`plans`] what a day is made of, [`schedule`] who is busy when, [`repeats`] how something
//! repeats, and [`reminders`] when to say something about it.
//! [`changes`] is about events that somebody makes or moves, [`moving`] about how they are drawn and moved, [`guests`]
//! about whom to tell, [`title`] about events that somebody types as a sentence, [`around`] about other places, and [`zones`]
//! about events in other time zones.

use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
};

use hub_protocol::calendar::{Occurrence, When};
use jiff::{
    ToSpan,
    civil::{Date, Weekday},
    tz::TimeZone,
};
pub use words::{day, day_and_time, here, span, week_number, when};

pub mod ahead;
pub mod around;
pub mod changes;
pub mod guests;
pub mod moving;
pub mod page;
pub mod paper;
pub mod plans;
pub mod reminders;
pub mod repeats;
pub mod schedule;
pub mod title;
mod words;
pub mod zones;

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

/// What tells each of them from the others, wherever it is and whatever changes about it.
pub fn keys<'a>(occurrences: impl IntoIterator<Item = &'a Occurrence>) -> Vec<u64> {
    let mut seen: HashMap<u64, u64> = HashMap::new();
    let keys = occurrences.into_iter().map(|occurrence| {
        let mut key = DefaultHasher::new();
        (occurrence.calendar, occurrence.event, occurrence.original).hash(&mut key);
        if occurrence.event.is_none() {
            (&occurrence.title, occurrence.starts_at).hash(&mut key);
        }
        let key = key.finish();
        let count = seen.entry(key).or_default();
        *count += 1;
        key.wrapping_add(*count)
    });
    keys.collect()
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

/// Puts things below each other so that none overlap: which one it is, its first day and its last. `count` is how many
/// days are shown. The first ones get the highest place, so what is more important or longer should come first.
pub fn bars(items: impl IntoIterator<Item = (usize, Date, Date)>, start: Date, count: usize) -> Vec<Bar> {
    let column = |day: Date| (day - start).get_days();
    let mut taken: Vec<Vec<bool>> = Vec::new();
    let mut bars = Vec::new();
    for (index, first, last) in items {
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
    /// Whether it lies on top of one that began earlier.
    pub on_top: bool,
}

/// How much later something has to begin to lie on top of another. The name of the lower one stays readable.
const NAME: f32 = 45.0 / MINUTES;
/// How much of a lower one still shows on its left.
const EDGE: f32 = 0.16;
/// Where the ones on top begin at the latest, however many lie on each other.
const DEEPEST: f32 = 0.6;

/// Shorter events are drawn as if they took this long, because nobody could read or hit them otherwise.
const SHORTEST: f32 = 20.0 / MINUTES;
const MINUTES: f32 = 24.0 * 60.0;

/// Puts what begins at about the same time next to each other. What begins later lies on top of what is still going on,
/// a bit to the right, so that everything stays wide enough to read.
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
        let (first, mut end) = (rest[0].1, rest[0].2);
        let size = 1 + rest[1..]
            .iter()
            .take_while(|(_, top, bottom)| {
                let joins = *top < end && *top < first + NAME - 1e-6;
                end = end.max(if joins { *bottom } else { end });
                joins
            })
            .count();
        let group;
        (group, rest) = rest.split_at(size);
        let below = |block: &&Block| group.iter().any(|(_, top, _)| block.top + block.height > *top + 1e-6);
        let left = blocks.iter().filter(below).map(|block| (block.left + EDGE).min(DEEPEST)).reduce(f32::max);
        side_by_side(group, left, &mut blocks);
    }
    blocks
}

/// `on_top` is where they begin when they lie on others.
fn side_by_side(group: &[(usize, f32, f32)], on_top: Option<f32>, blocks: &mut Vec<Block>) {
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
    let from = on_top.unwrap_or(0.0);
    let width = (1.0 - from) / columns.len() as f32;
    for (&(index, top, bottom), column) in group.iter().zip(places) {
        let is_free = |other: &&Vec<(f32, f32)>| other.iter().all(|(from, to)| *to <= top || *from >= bottom);
        let wide = 1 + columns[column + 1..].iter().take_while(is_free).count();
        blocks.push(Block {
            index,
            top,
            height: bottom - top,
            left: from + column as f32 * width,
            width: wide as f32 * width,
            on_top: on_top.is_some(),
        });
    }
}

/// Which bars there is room for, and the items that are left out on each day.
pub fn fit(bars: Vec<Bar>, lanes: usize) -> (Vec<Bar>, [Vec<usize>; 7]) {
    let mut full = [false; 7];
    for bar in bars.iter().filter(|bar| bar.lane >= lanes) {
        full[bar.from..=bar.to].fill(true);
    }
    let mut more: [Vec<usize>; 7] = Default::default();
    let shown = bars.into_iter().filter(|bar| {
        // The last lane of a day that is too full says how many more there are.
        let fits = bar.lane + 1 < lanes || (bar.lane < lanes && !full[bar.from..=bar.to].contains(&true));
        if !fits {
            more[bar.from..=bar.to].iter_mut().for_each(|hidden| hidden.push(bar.index));
        }
        fits
    });
    (shown.collect(), more)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_days_say_how_many_more() {
        let bar = |lane, from, to| Bar { index: 0, lane, from, to, continues_before: false, continues_after: false };
        let (shown, more) = fit(vec![bar(0, 0, 6), bar(1, 0, 1), bar(2, 0, 0), bar(1, 3, 3)], 2);
        // The one over two days had the last lane, which the first day needs for its count.
        assert_eq!(shown, [bar(0, 0, 6), bar(1, 3, 3)]);
        assert_eq!(more.map(|hidden| hidden.len()), [2, 1, 0, 0, 0, 0, 0]);
    }
}
