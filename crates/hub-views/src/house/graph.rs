//! The history of a value over time: which stretch of it somebody looks at, and what stands beside it.

use hub_protocol::house::{Graph, ValueNow};
use hub_words::{Region, count};
use jiff::{Timestamp, ToSpan, civil::Date, tz::TimeZone};
use serde_json::Value;

use super::{measure, plain};

const MINUTE: f64 = 60_000.;
const DAY: f64 = 24. * 60. * MINUTE;

/// From when to when, in milliseconds since 1970.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    pub from: f64,
    pub to: f64,
}

/// What people choose from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Range {
    Hour,
    Day,
    Week,
    Month,
    Year,
}

impl Range {
    pub const ALL: [Self; 5] = [Self::Hour, Self::Day, Self::Week, Self::Month, Self::Year];

    pub fn name(self) -> &'static str {
        match self {
            Self::Hour => "Hour",
            Self::Day => "Day",
            Self::Week => "Week",
            Self::Month => "Month",
            Self::Year => "Year",
        }
    }

    pub fn length(self) -> f64 {
        match self {
            Self::Hour => 60. * MINUTE,
            Self::Day => DAY,
            Self::Week => 7. * DAY,
            Self::Month => 30. * DAY,
            Self::Year => 365. * DAY,
        }
    }

    /// The one that comes closest to this stretch.
    pub fn of(span: Span) -> Option<Self> {
        Self::ALL.into_iter().find(|range| (span.length() / range.length() - 1.).abs() < 0.01)
    }
}

impl Span {
    /// Nobody can see more in less than this, or in more.
    const LEAST: f64 = 2. * MINUTE;
    const MOST: f64 = 10. * 366. * DAY;

    /// The time until now.
    pub fn last(length: f64, now: f64) -> Self {
        Self { from: now - length, to: now }
    }

    pub fn length(self) -> f64 {
        self.to - self.from
    }

    /// Where a moment is, from 0 on the left to 1 on the right.
    pub fn share(self, at: f64) -> f64 {
        (at - self.from) / self.length()
    }

    pub fn at(self, share: f64) -> f64 {
        self.from + self.length() * share
    }

    /// Shows this many times as much. What is at `share` stays where it is, unless that would show the future.
    pub fn zoom(self, share: f64, times: f64, now: f64) -> Self {
        let length = (self.length() * times).clamp(Self::LEAST, Self::MOST);
        let from = self.at(share) - length * share;
        Self { from, to: from + length }.until(now)
    }

    /// Moves by this share of what is seen. More than 0 goes forward in time.
    pub fn pan(self, share: f64, now: f64) -> Self {
        let by = self.length() * share;
        Self { from: self.from + by, to: self.to + by }.until(now)
    }

    fn until(self, now: f64) -> Self {
        let over = (self.to - now).max(0.);
        Self { from: self.from - over, to: self.to - over }
    }

    /// With as much on both sides, so that whoever moves sees something there at once.
    pub fn wider(self, now: f64) -> Self {
        let length = self.length();
        Self { from: self.from - length, to: (self.to + length).min(now.max(self.to)) }
    }

    pub fn has(self, other: Self) -> bool {
        self.from <= other.from && self.to >= other.to
    }
}

/// A moment that is named below a graph.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub at: f64,
    pub words: String,
    /// A new day among hours, or a new year among months.
    pub is_big: bool,
}

/// How far the marks are from each other.
#[derive(Debug, Clone, Copy)]
enum Every {
    Minutes(i64),
    Days(i64),
    Months(i64),
}

const STEPS: [Every; 22] = [
    Every::Minutes(1),
    Every::Minutes(2),
    Every::Minutes(5),
    Every::Minutes(10),
    Every::Minutes(15),
    Every::Minutes(30),
    Every::Minutes(60),
    Every::Minutes(120),
    Every::Minutes(180),
    Every::Minutes(360),
    Every::Minutes(720),
    Every::Days(1),
    Every::Days(2),
    Every::Days(7),
    Every::Days(14),
    Every::Months(1),
    Every::Months(2),
    Every::Months(3),
    Every::Months(6),
    Every::Months(12),
    Every::Months(24),
    Every::Months(60),
];

impl Every {
    fn length(self) -> f64 {
        match self {
            Self::Minutes(count) => count as f64 * MINUTE,
            Self::Days(count) => count as f64 * DAY,
            Self::Months(count) => count as f64 * 365.25 / 12. * DAY,
        }
    }
}

/// The round moments in a stretch of time, not more than `most` of them.
pub fn marks(span: Span, most: usize, zone: &TimeZone, region: &Region) -> Vec<Mark> {
    let fits = |every: &Every| span.length() / every.length() <= most.max(1) as f64;
    let every = STEPS.into_iter().find(fits).unwrap_or(STEPS[STEPS.len() - 1]);
    let Ok(first) = Timestamp::from_millisecond(span.from as i64) else { return Vec::new() };
    let start = zone.to_datetime(first).date();
    let begins =
        |day: Date| day.to_zoned_datetime(zone.clone()).ok().map(|day| day.timestamp().as_millisecond() as f64);
    let mut marks = Vec::new();
    match every {
        Every::Minutes(step) => {
            let mut day = start;
            while begins(day).is_some_and(|begin| begin <= span.to) {
                for minute in (0..24 * 60).step_by(step as usize) {
                    let time = day.at((minute / 60) as i8, (minute % 60) as i8, 0, 0);
                    let Ok(at) = time.to_zoned_datetime(zone.clone()) else { continue };
                    // An hour that a clock change leaves out would be there twice.
                    if at.datetime() != time {
                        continue;
                    }
                    let is_big = minute == 0;
                    let words = if is_big { short_day(day) } else { region.time(time.time()) };
                    marks.push(Mark { at: at.timestamp().as_millisecond() as f64, words, is_big });
                }
                let Ok(next) = day.tomorrow() else { break };
                day = next;
            }
        }
        Every::Days(step) => {
            // Counted from a Monday, so that they don't jump when somebody moves on.
            let monday = Date::constant(2024, 1, 1);
            let since = monday.until(start).map_or(0, |span| i64::from(span.get_days()));
            let mut day = start.saturating_sub(since.rem_euclid(step).days());
            while let Some(at) = begins(day).filter(|at| *at <= span.to) {
                marks.push(Mark { at, words: short_day(day), is_big: day.day() == 1 && step == 1 });
                day = day.saturating_add(step.days());
            }
        }
        Every::Months(step) => {
            let months = i64::from(start.year()) * 12 + i64::from(start.month()) - 1;
            let mut month = months - months.rem_euclid(step);
            while let Some((day, at)) = Date::new((month / 12) as i16, (month % 12 + 1) as i8, 1)
                .ok()
                .and_then(|day| Some((day, begins(day).filter(|at| *at <= span.to)?)))
            {
                let is_big = day.month() == 1;
                let words = if is_big { day.year().to_string() } else { day.strftime("%b").to_string() };
                marks.push(Mark { at, words, is_big });
                month += step;
            }
        }
    }
    marks.retain(|mark| mark.at >= span.from && mark.at <= span.to);
    marks
}

fn short_day(day: Date) -> String {
    day.strftime("%-d %b").to_string()
}

/// What people know as a share of a whole. A blind that always stands at 75% is a line at that height, and not in the middle.
const OF_A_WHOLE: [&str; 7] = ["Position", "Brightness", "Level", "Volume", "Speed", "Tilt", "Battery level"];

/// The numbers beside a graph whose values are between these two.
pub fn scale(graph: &Graph, lowest: f64, highest: f64) -> Vec<f64> {
    let is_whole = graph.unit.as_deref() == Some("%") && OF_A_WHOLE.contains(&graph.name.as_str());
    match is_whole && lowest >= 0. && highest <= 100. {
        true => QUARTERS.to_vec(),
        false => levels(lowest, highest, graph.unit.as_deref()),
    }
}

/// Of a whole, in percent.
const QUARTERS: [f64; 5] = [0., 25., 50., 75., 100.];

/// Round numbers from below the lowest one to above the highest one. Zero is only there if the numbers come close to it: a
/// room between 20° and 22° would be a flat line otherwise.
fn levels(lowest: f64, highest: f64, unit: Option<&str>) -> Vec<f64> {
    if unit == Some("%") && lowest >= 0. && highest <= 100. && highest - lowest > 25. {
        return QUARTERS.to_vec();
    }
    let lowest = if lowest > 0. && lowest < highest * 0.4 { 0. } else { lowest };
    // What hardly changes stays a line in the middle.
    let least = if unit.is_some_and(|unit| unit.starts_with('°')) { 1. } else { highest.abs().max(1.) * 0.02 };
    let missing = (least - (highest - lowest)).max(0.) / 2.;
    let (lowest, highest) = (if lowest == 0. { 0. } else { lowest - missing }, highest + missing);
    let raw = (highest - lowest) / 4.;
    let power = 10_f64.powf(raw.log10().floor());
    let step = [1., 2., 2.5, 5., 10.].into_iter().map(|times| times * power).find(|step| *step >= raw * 0.999);
    let step = step.unwrap_or(10. * power);
    let (first, last) = ((lowest / step + 1e-6).floor() as i64, (highest / step - 1e-6).ceil() as i64);
    (first..=last.max(first + 1)).map(|times| times as f64 * step).collect()
}

/// A number in the unit that people count in here.
pub fn in_their_unit<'a>(value: f64, unit: Option<&'a str>, region: &Region) -> (f64, Option<&'a str>) {
    match unit {
        Some("°C") if region.counts_in_fahrenheit() => (value * 1.8 + 32., Some("°F")),
        unit => (value, unit),
    }
}

/// Devices calculate with fractions of two, and hardly any measures more than four digits.
fn as_exact_as_it_is(number: f64, unit: Option<&str>) -> f64 {
    let digits = match number.abs() {
        _ if unit == Some("%") => 1,
        size if size >= 1000. => 0,
        size if size >= 100. => 1,
        size if size >= 10. => 2,
        _ => 3,
    };
    let times = 10_f64.powi(digits);
    (number * times).round() / times
}

/// A yes or no of a graph, in the words for what it is about. "On: No" would be one word too many.
pub fn yes_or_no(graph: &Graph, is_so: bool) -> &str {
    match (&graph.sides, graph.name.as_str(), is_so) {
        (Some(sides), ..) => &sides[usize::from(is_so)],
        (_, "On", true) => "On",
        (_, "On", false) => "Off",
        (.., true) => "Yes",
        (.., false) => "No",
    }
}

/// The same for a value that stands beside its name.
pub fn as_it_is(value: &ValueNow, region: &Region) -> String {
    match (&value.value, &value.sides) {
        (Value::Bool(is_so), Some(sides)) => sides[usize::from(*is_so)].clone(),
        (of, _) => of_key(&value.key, of, value.unit.as_deref(), region),
    }
}

/// A value of the history. What a device of a plugin does is a word of code there, such as `docked`.
pub fn of_key(key: &str, value: &Value, unit: Option<&str>, region: &Region) -> String {
    match value.as_str() {
        Some(word) if ["state", "mode"].contains(&key) && !word.is_empty() => plain(word),
        _ => exactly(value, unit, region),
    }
}

/// A value with all that it says, for whoever wants to know exactly.
pub fn exactly(value: &Value, unit: Option<&str>, region: &Region) -> String {
    match value {
        Value::Null => "Unknown".into(),
        Value::Bool(true) => "Yes".into(),
        Value::Bool(false) => "No".into(),
        Value::String(text) if text.is_empty() => "Empty".into(),
        Value::String(text) => text.clone(),
        Value::Number(number) => {
            let (number, unit) = in_their_unit(number.as_f64().unwrap_or_default(), unit, region);
            let rounded = as_exact_as_it_is(number, unit);
            if (rounded * 10.).fract() == 0. && rounded.abs() < 100. {
                return measure(rounded, unit, region);
            }
            let (whole, rest) = (rounded.abs().trunc(), rounded.abs().fract());
            let rest = format!("{rest:.3}");
            let rest = rest.trim_start_matches('0').trim_end_matches('0').trim_end_matches('.');
            let sign = if rounded < 0. { "−" } else { "" };
            let text = format!("{sign}{}{rest}", count(whole as u64));
            match unit {
                None | Some("") => text,
                Some(unit) if unit.starts_with('°') => format!("{text}°"),
                Some("%") => format!("{text}%"),
                Some(unit) => format!("{text} {unit}"),
            }
        }
        Value::Array(all) if all.is_empty() => "None".into(),
        Value::Array(all) => all.iter().map(|one| exactly(one, unit, region)).collect::<Vec<_>>().join(", "),
        Value::Object(parts) => {
            let parts = parts.iter().map(|(name, value)| format!("{name}: {}", exactly(value, None, region)));
            parts.collect::<Vec<_>>().join(", ")
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn oslo() -> TimeZone {
        TimeZone::get("Europe/Oslo").unwrap()
    }

    fn at(text: &str) -> f64 {
        text.parse::<Timestamp>().unwrap().as_millisecond() as f64
    }

    fn words(from: &str, to: &str, most: usize) -> Vec<String> {
        let span = Span { from: at(from), to: at(to) };
        marks(span, most, &oslo(), &Region::from_locale("nb-NO")).into_iter().map(|mark| mark.words).collect()
    }

    #[test]
    fn a_share_of_a_whole_shows_the_whole() {
        let of = |name: &str| {
            let graph = Graph { name: name.into(), unit: Some("%".into()), ..Graph::default() };
            scale(&graph, 74., 76.)
        };
        assert_eq!(of("Position"), QUARTERS);
        assert_eq!(of("Humidity"), [74., 74.5, 75., 75.5, 76.]);
    }

    #[test]
    fn a_state_has_the_word_that_people_use() {
        let region = Region::from_locale("nb-NO");
        let value = |more: serde_json::Value| {
            let mut value = json!({ "key": "is_on", "group": "", "name": "Lock", "at": "2027-01-02T01:00:00Z" });
            value.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            as_it_is(&serde_json::from_value(value).unwrap(), &region)
        };
        assert_eq!(value(json!({ "value": false, "sides": ["Locked", "Unlocked"] })), "Locked");
        assert_eq!(value(json!({ "value": false })), "No");
        assert_eq!(value(json!({ "key": "state", "value": "left_open" })), "Left open");
        assert_eq!(value(json!({ "key": "title", "value": "left_open" })), "left_open");
        let graph = Graph { name: "On".into(), ..Graph::default() };
        assert_eq!((yes_or_no(&graph, true), yes_or_no(&graph, false)), ("On", "Off"));
        let graph = Graph { sides: Some(["Closed".into(), "Open".into()]), ..graph };
        assert_eq!(yes_or_no(&graph, true), "Open");
    }

    #[test]
    fn marks_are_round() {
        let day = words("2026-12-30T13:12:00Z", "2026-12-31T13:12:00Z", 8);
        assert_eq!(day, ["15:00", "18:00", "21:00", "31 Dec", "03:00", "06:00", "09:00", "12:00"]);
        let week = words("2026-12-24T13:12:00Z", "2026-12-31T13:12:00Z", 7);
        assert_eq!(week, ["25 Dec", "26 Dec", "27 Dec", "28 Dec", "29 Dec", "30 Dec", "31 Dec"]);
        let year = words("2026-01-15T00:00:00Z", "2027-01-15T00:00:00Z", 6);
        assert_eq!(year, ["Mar", "May", "Jul", "Sep", "Nov", "2027"]);
        assert_eq!(words("2026-12-31T13:00:00Z", "2026-12-31T13:10:00Z", 5).len(), 6);
        // In this night the clock jumps from 2 to 3.
        let jump = words("2026-03-28T23:30:00Z", "2026-03-29T03:30:00Z", 6);
        assert_eq!(jump, ["01:00", "03:00", "04:00", "05:00"]);
    }

    #[test]
    fn nobody_sees_the_future() {
        let day = Span::last(Range::Day.length(), 1000. * DAY);
        assert_eq!(Range::of(day), Some(Range::Day));
        assert_eq!(day.pan(0.5, 1000. * DAY), day);
        assert_eq!(day.pan(-0.5, 1000. * DAY).to, 999.5 * DAY);
        let closer = day.zoom(0.25, 0.5, 1000. * DAY);
        assert_eq!((closer.length(), closer.share(day.at(0.25))), (0.5 * DAY, 0.25));
        assert_eq!(day.zoom(0.5, 2., 1000. * DAY).to, 1000. * DAY);
        assert!(day.zoom(0.5, 0., 1000. * DAY).length() > 0.);
        assert!(day.wider(1000. * DAY).has(day));
    }

    #[test]
    fn numbers_beside_a_graph_are_round() {
        assert_eq!(levels(20.3, 21.9, Some("°C")), [20., 20.5, 21., 21.5, 22.]);
        assert_eq!(levels(21., 21., Some("°C")), [20.5, 20.75, 21., 21.25, 21.5]);
        assert_eq!(levels(0., 100., Some("%")), [0., 25., 50., 75., 100.]);
        assert_eq!(levels(3., 1180., Some("W")), [0., 500., 1000., 1500.]);
        assert_eq!(levels(0., 0., Some("W")).first(), Some(&0.));
    }

    #[test]
    fn values_say_all_that_they_are() {
        let of = |value, unit| exactly(&value, unit, &Region::from_locale("nb-NO"));
        assert_eq!(of(json!(21.46), Some("°C")), "21.46°");
        assert_eq!(of(json!(21.5), Some("°C")), "21.5°");
        assert_eq!(of(json!(230_141), Some("mV")), "230,141 mV");
        assert_eq!(of(json!(-0.013), Some("A")), "−0.013 A");
        assert_eq!(of(json!(true), None), "Yes");
        assert_eq!(of(json!([1, 2]), None), "1, 2");
        assert_eq!(of(json!({ "Label": "room", "Value": "Oscar" }), None), "Label: room, Value: Oscar");
        assert_eq!(exactly(&json!(20), Some("°C"), &Region::from_locale("en-US")), "68°");
    }
}
