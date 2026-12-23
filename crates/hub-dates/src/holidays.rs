//! Public holidays from the open source project `holidays`, corrected by what governments published, and other ready-made
//! calendars of a country, such as flag days. `tools/update_holidays.py` refreshes the first kind; the others are rules in
//! `data/ready_made.json`.

use std::{
    collections::{BTreeMap, HashMap},
    io::Read,
    sync::{Arc, LazyLock, Mutex},
};

use hub_protocol::calendar::{Anchor, Church, Country, DayRule, ReadyMade, Region};
use jiff::{
    ToSpan,
    civil::{Date, Weekday},
    tz::TimeZone,
};
use serde::Deserialize;

use crate::rule_days;

/// What there is about a country, so that the days are only read when somebody wants them.
#[derive(Deserialize)]
struct Listed {
    code: String,
    name: String,
    regions: Vec<(String, String, Vec<String>)>,
    more: Vec<String>,
    /// Where its days are in the packed file.
    at: usize,
    end: usize,
}

#[derive(Default, Deserialize)]
struct Entry {
    #[serde(default)]
    days: Vec<Holiday>,
    #[serde(default)]
    regions: BTreeMap<String, Entry>,
    /// The national ones that a region does not have.
    #[serde(default)]
    without: Vec<Date>,
    /// Other kinds, such as `optional`.
    #[serde(default)]
    more: BTreeMap<String, Vec<Holiday>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Holiday {
    pub day: Date,
    /// In the language of the country.
    pub local_name: String,
    pub english_name: String,
    /// Not 0 if it depends on somebody seeing the moon, so that nobody knows it for certain before.
    #[serde(default)]
    open: u8,
    /// Such as `At half-mast`.
    #[serde(skip)]
    pub note: Option<String>,
}

impl Holiday {
    pub fn depends_on_moon(&self) -> bool {
        self.open != 0
    }
}

#[derive(Deserialize)]
struct Ruled {
    country: String,
    id: String,
    name: String,
    about: String,
    icon: String,
    days: Vec<RuledDay>,
}

#[derive(Deserialize)]
struct RuledDay {
    /// `01-21` every year, `2025-09-08` once, `easter+49`, or `sunday>=02-08` for the first one from that day on.
    on: String,
    name: String,
    english: String,
    note: Option<String>,
    from: Option<i16>,
    until: Option<i16>,
    /// It moves by `moves` days for as long as it falls on one of these, such as `sunday`.
    #[serde(default)]
    avoid: Vec<String>,
    #[serde(default)]
    moves: i32,
}

static PACKED: &[u8] = include_bytes!("../data/holidays.bin");

static LISTED: LazyLock<Vec<Listed>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../data/holidays.json")).unwrap_or_default());

static RULED: LazyLock<Vec<Ruled>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../data/ready_made.json")).unwrap_or_default());

fn listed(country: &str) -> Option<&'static Listed> {
    LISTED.iter().find(|listed| listed.code == country)
}

fn entry(country: &str) -> Option<Arc<Entry>> {
    static KNOWN: LazyLock<Mutex<HashMap<String, Arc<Entry>>>> = LazyLock::new(Mutex::default);
    let mut known = KNOWN.lock().unwrap_or_else(|broken| broken.into_inner());
    if let Some(entry) = known.get(country) {
        return Some(entry.clone());
    }
    let place = listed(country)?;
    let mut text = String::new();
    flate2::read::GzDecoder::new(PACKED.get(place.at..place.end)?).read_to_string(&mut text).ok()?;
    let entry = Arc::new(serde_json::from_str::<Entry>(&text).ok()?);
    known.insert(country.to_owned(), entry.clone());
    Some(entry)
}

/// What a kind of the open source project is called here.
fn described(kind: &str) -> Option<(&'static str, &'static str, &'static str)> {
    Some(match kind {
        "optional" => ("Optional holidays", "Days that some people have off, or can choose to take", "🌼"),
        "bank" => ("Bank holidays", "Days the banks are closed", "🏦"),
        "half_day" => ("Half days", "Days that end early", "🌗"),
        "government" => ("Government holidays", "Days public offices are closed", "🏛️"),
        "school" => ("School closing days", "Days schools are closed", "🏫"),
        "unofficial" => ("Days to know", "Days that people celebrate without having them off", "💐"),
        "workday" => ("Special working days", "Days that are special, or worked to make up for others", "💼"),
        "de_facto" => ("Days nearly everybody has off", "Though the law does not say so", "🌻"),
        "armed_forces" => ("Armed forces", "Days off for the armed forces", "🎖️"),
        "catholic" => ("Catholic holidays", "Days off for Catholics", "⛪"),
        "orthodox" => ("Orthodox holidays", "Days off for Orthodox Christians", "☦️"),
        "christian" => ("Christian holidays", "Days off for Christians", "⛪"),
        "islamic" => ("Muslim holidays", "Days off for Muslims", "🌙"),
        "hebrew" => ("Jewish holidays", "Days off for Jews", "🕎"),
        "hindu" => ("Hindu holidays", "Days off for Hindus", "🪔"),
        // The smaller groups have a day or two each.
        _ => return None,
    })
}

fn ready_made(country: &str, kind: &str) -> Option<ReadyMade> {
    if let Some(ruled) = ruled(country, kind) {
        let Ruled { id, name, about, icon, .. } = ruled;
        return Some(ReadyMade { id: id.clone(), name: name.clone(), about: about.clone(), icon: icon.clone() });
    }
    let (name, about, icon) = described(kind)?;
    Some(ReadyMade { id: kind.into(), name: name.into(), about: about.into(), icon: icon.into() })
}

fn ruled(country: &str, kind: &str) -> Option<&'static Ruled> {
    RULED.iter().find(|ruled| ruled.country == country && ruled.id == kind)
}

pub fn countries() -> Vec<Country> {
    let mut countries: Vec<_> = LISTED
        .iter()
        .map(|listed| {
            let all = |kinds: &[String]| kinds.iter().filter_map(|kind| ready_made(&listed.code, kind)).collect();
            let ruled = RULED.iter().filter(|ruled| ruled.country == listed.code);
            let mut more: Vec<_> = ruled.filter_map(|ruled| ready_made(&listed.code, &ruled.id)).collect();
            more.extend::<Vec<_>>(all(&listed.more));
            let region = |(code, name, more): &(String, String, Vec<String>)| Region {
                code: code.clone(),
                name: name.clone(),
                more: all(&more.iter().filter(|kind| !listed.more.contains(kind)).cloned().collect::<Vec<_>>()),
            };
            Country {
                code: listed.code.clone(),
                name: listed.name.clone(),
                regions: listed.regions.iter().map(region).collect(),
                more,
            }
        })
        .collect();
    countries.sort_by(|a, b| a.name.cmp(&b.name));
    countries
}

pub fn exists(country: &str, region: Option<&str>, kind: Option<&str>) -> bool {
    let Some(listed) = listed(country) else { return false };
    let region = region.map(|region| listed.regions.iter().find(|(code, ..)| code == region));
    if matches!(region, Some(None)) {
        return false;
    }
    let there = region.flatten().map_or(&[][..], |(_, _, more)| more);
    kind.is_none_or(|kind| {
        let has = |more: &[String]| more.iter().any(|known| known == kind);
        ruled(country, kind).is_some() || (described(kind).is_some() && (has(&listed.more) || has(there)))
    })
}

/// The holidays from `from` up to but not including `to`, in order. `kind` is one of [`Country::more`], or none for the
/// public ones.
pub fn between(country: &str, region: Option<&str>, kind: Option<&str>, from: Date, to: Date) -> Vec<Holiday> {
    let mut found: Vec<Holiday> = match kind.and_then(|kind| ruled(country, kind)) {
        Some(ruled) => ruled.days.iter().flat_map(|day| day.between(from, to)).collect(),
        None => {
            let Some(entry) = entry(country) else { return vec![] };
            let region = region.and_then(|region| entry.regions.get(region));
            match kind {
                Some(kind) => {
                    let own = region.and_then(|region| region.more.get(kind));
                    own.or_else(|| entry.more.get(kind)).cloned().unwrap_or_default()
                }
                None => {
                    let national = entry.days.iter();
                    let here =
                        national.filter(|holiday| region.is_none_or(|region| !region.without.contains(&holiday.day)));
                    here.chain(region.iter().flat_map(|region| &region.days)).cloned().collect()
                }
            }
        }
    };
    found.retain(|holiday| holiday.day >= from && holiday.day < to);
    found.sort_by_key(|holiday| holiday.day);
    found
}

impl RuledDay {
    fn between(&self, from: Date, to: Date) -> Vec<Holiday> {
        let days = (from.year() - 1..=to.year() + 1)
            .filter(|year| self.from.is_none_or(|first| *year >= first) && self.until.is_none_or(|last| *year <= last));
        days.filter_map(|year| {
            let mut day = falls_on(&self.on, year)?;
            for _ in 0..7 {
                let avoided = self.avoid.iter().any(|what| match weekday(what) {
                    Some(weekday) => day.weekday() == weekday,
                    None => falls_on(what, year) == Some(day),
                });
                if !avoided || self.moves == 0 {
                    break;
                }
                day = day.checked_add(self.moves.days()).ok()?;
            }
            Some(Holiday {
                day,
                local_name: self.name.clone(),
                english_name: self.english.clone(),
                open: 0,
                note: self.note.clone(),
            })
        })
        .collect()
    }
}

fn weekday(name: &str) -> Option<Weekday> {
    use Weekday::*;
    let names = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];
    let days = [Monday, Tuesday, Wednesday, Thursday, Friday, Saturday, Sunday];
    names.iter().position(|known| *known == name).map(|index| days[index])
}

/// The day that something like [`RuledDay::on`] means in a year.
fn falls_on(on: &str, year: i16) -> Option<Date> {
    let date = |text: &str| {
        let (month, day) = text.split_once('-')?;
        Date::new(year, month.parse().ok()?, day.parse().ok()?).ok()
    };
    if let Some(away) = on.strip_prefix("easter") {
        let rule = DayRule { anchor: Anchor::Easter { church: Church::Western }, shifts: vec![] };
        let (first, last) = (Date::new(year, 1, 1).ok()?, Date::new(year, 12, 31).ok()?);
        let easter = rule_days(&rule, first, last, &TimeZone::UTC).first()?.day;
        let away: i32 = if away.is_empty() { 0 } else { away.parse().ok()? };
        return easter.checked_add(away.days()).ok();
    }
    if let Some((name, from)) = on.split_once(">=") {
        let (weekday, from) = (weekday(name)?, date(from)?);
        return if from.weekday() == weekday { Some(from) } else { from.nth_weekday(1, weekday).ok() };
    }
    match on.len() {
        10 => on.parse().ok().filter(|day: &Date| day.year() == year),
        _ => date(on),
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn all(country: &str, region: Option<&str>, kind: Option<&str>, year: i16) -> Vec<Holiday> {
        between(country, region, kind, date(year, 1, 1), date(year + 1, 1, 1))
    }

    #[test]
    fn every_ready_made_day_can_be_worked_out() {
        assert!(!RULED.is_empty() && LISTED.len() > 200);
        for ruled in RULED.iter() {
            assert!(exists(&ruled.country, None, Some(&ruled.id)));
            for day in &ruled.days {
                let found = day.between(date(2024, 1, 1), date(2034, 1, 1));
                assert!(!found.is_empty(), "{}: {}", ruled.country, day.on);
                assert!(day.avoid.iter().all(|what| weekday(what).is_some() || falls_on(what, 2027).is_some()));
            }
        }
    }

    #[test]
    fn a_state_has_its_own_list() {
        let days: Vec<_> = all("IN", Some("RJ"), None, 2027).iter().map(|found| found.day).collect();
        // From the notification of the government of Rajasthan.
        let official = [
            (1, 15),
            (1, 26),
            (2, 13),
            (3, 6),
            (3, 10),
            (3, 22),
            (3, 23),
            (3, 26),
            (4, 7),
            (4, 11),
            (4, 14),
            (4, 15),
            (4, 19),
            (5, 8),
            (5, 17),
            (6, 7),
            (6, 16),
            (8, 9),
            (8, 15),
            (8, 17),
            (8, 25),
            (9, 4),
            (9, 10),
            (9, 30),
            (10, 2),
            (10, 7),
            (10, 9),
            (10, 29),
            (10, 30),
            (10, 31),
            (11, 14),
            (12, 25),
        ];
        assert_eq!(days, official.map(|(month, day)| date(2027, month, day)));
        let open: Vec<_> = all("IN", Some("RJ"), None, 2027).into_iter().filter(Holiday::depends_on_moon).collect();
        assert_eq!(open.len(), 4, "{open:?}");
        assert!(all("IN", Some("RJ"), Some("optional"), 2027).iter().any(|found| found.day == date(2027, 10, 18)));
    }

    #[test]
    fn flag_days_follow_the_law() {
        let flags = |year| all("NO", None, Some("flag-days"), year);
        assert_eq!((flags(2026).len(), flags(2027).len()), (15, 14));
        assert!(flags(2027).iter().all(|found| found.day != date(2027, 2, 21)));
        let on = |country, name: &str, year| {
            all(country, None, Some("flag-days"), year).into_iter().find(|found| found.local_name == name).unwrap().day
        };
        // The 27th is a Sunday, and the 17th of May 2027 the Monday after Pentecost.
        assert_eq!(on("NL", "Koningsdag", 2025), date(2025, 4, 26));
        assert_eq!(on("NL", "Verjaardag koningin Máxima", 2027), date(2027, 5, 18));
        assert_eq!(on("IS", "Sjómannadagurinn", 2028), date(2028, 6, 11));
        assert_eq!(on("DE", "Volkstrauertag", 2027), date(2027, 11, 14));
    }
}
