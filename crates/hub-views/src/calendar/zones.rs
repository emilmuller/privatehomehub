//! Events in other time zones: a call with somebody in Jaipur, or a flight that ends in Lisbon.
//!
//! Everything is shown as the clocks here say it, see [`here`]. This says what they show there, and helps whoever sets that.

use hub_protocol::calendar::When;
use hub_words::Region;
pub use hub_zones::show_the_same;
use hub_zones::{around_the_world, name_of, town_of, towns};
use jiff::{Timestamp, ZonedDateTime, civil::DateTime, tz::TimeZone};

use super::here;

/// What the clocks show where an event starts and ends, if that is another time than here. Such as `14:00 to 17:00 Lisbon
/// time`, or `Ends at 13:35 Lisbon time` for a flight there.
pub fn there(when: &When, now: &ZonedDateTime, region: &Region) -> Option<String> {
    let When::Times { start, end, time_zone, end_time_zone } = when else { return None };
    let local = here(when, now.time_zone());
    let ends_in = end_time_zone.as_ref().unwrap_or(time_zone);
    // Nobody lives in UTC. Calendars only write times that way.
    let is_elsewhere = |zone: &str, at: DateTime| town_of(zone).is_some() && !show_the_same(zone, now.time_zone(), at);
    let time = |zone: &str, at: DateTime| format!("{} {} time", region.time(at.time()), name_of(zone));
    let words = match (is_elsewhere(time_zone, *start), is_elsewhere(ends_in, *end)) {
        (false, false) => return None,
        (true, true) if ends_in == time_zone => format!("{} to {}", region.time(start.time()), time(time_zone, *end)),
        (true, true) => format!("{} to {}", time(time_zone, *start), time(ends_in, *end)),
        (true, false) => format!("Starts at {}", time(time_zone, *start)),
        (false, true) => format!("Ends at {}", time(ends_in, *end)),
    };
    let (there, here) = match is_elsewhere(time_zone, *start) {
        true => (start.date(), local.start().date()),
        false => (end.date(), local.end().date()),
    };
    Some(if there == here { words } else { format!("{words}, {}", there.strftime("%A %-d %B")) })
}

/// The time zones of an event that somebody is editing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Zones {
    pub start: String,
    /// Only if it ends in another one, like a flight.
    pub end: Option<String>,
}

impl Zones {
    /// Those of an event. `own` is for one that takes whole days, in case it gets a time.
    pub fn of(when: &When, own: String) -> Self {
        match when {
            When::Times { time_zone, end_time_zone, .. } => {
                Self { start: time_zone.clone(), end: end_time_zone.clone() }
            }
            When::Days { .. } => Self { start: own, end: None },
        }
    }

    pub fn when(&self, start: DateTime, end: DateTime) -> When {
        // An event cannot end before it starts. It only looks like that when somebody flies west.
        let end = if self.end.is_some() { end } else { end.max(start) };
        When::Times { start, end, time_zone: self.start.clone(), end_time_zone: self.end.clone() }
    }

    /// What clocks where it starts show when those where it ends show `at`.
    pub fn where_it_starts(&self, at: DateTime) -> DateTime {
        let Some(end) = &self.end else { return at };
        let there = || Some(at.in_tz(end).ok()?.in_tz(&self.start).ok()?.datetime());
        there().unwrap_or(at)
    }

    pub fn set_start(&mut self, zone: String) {
        self.start = zone;
        self.end.take_if(|end| *end == self.start);
    }

    pub fn set_end(&mut self, zone: Option<String>) {
        self.end = zone.filter(|zone| *zone != self.start);
    }

    /// Whether clocks here show another time than where it starts or ends.
    pub fn are_elsewhere(&self, here: &TimeZone, start: DateTime, end: DateTime) -> bool {
        let ends_in = self.end.as_ref().unwrap_or(&self.start);
        !show_the_same(&self.start, here, start) || !show_the_same(ends_in, here, end)
    }
}

/// An event that a calendar wrote in UTC is about a time here, and people edit it as such. One that repeats stays as it is,
/// because it moves by an hour when the clocks here change.
pub fn to_edit(when: When, repeats: bool, zone: &TimeZone) -> When {
    let is_no_place = |name: &str| matches!(name, "UTC" | "GMT" | "Zulu") || name.starts_with("Etc/");
    match &when {
        When::Times { time_zone, end_time_zone: None, .. } if !repeats && is_no_place(time_zone) => here(&when, zone),
        _ => when,
    }
}

/// A time zone to choose, by a town that people know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoneOption {
    pub zone: String,
    /// Such as `Lisbon, Portugal`.
    pub name: String,
    /// One of very many, for whoever searches for it.
    pub is_deep: bool,
}

/// All of them: first a well-known town for every other time that clocks in the world show at that moment, from west to east,
/// then all large towns. `also` are those of the event, which are always there.
pub fn zone_options(also: &Zones, here: &TimeZone, at: Timestamp) -> Vec<ZoneOption> {
    let option = |town: &hub_zones::Town, is_deep| ZoneOption {
        zone: town.zone.to_owned(),
        name: format!("{}, {}", town.name, town.country),
        is_deep,
    };
    let own = here.to_offset(at).seconds() / 60;
    let unknown = [Some(&also.start), also.end.as_ref()].into_iter().flatten().filter(|zone| town_of(zone).is_none());
    let mut options: Vec<ZoneOption> =
        unknown.map(|zone| ZoneOption { zone: zone.clone(), name: name_of(zone), is_deep: false }).collect();
    options.dedup();
    let around = around_the_world(at).into_iter().filter(|(_, ahead)| *ahead != own);
    options.extend(around.map(|(town, _)| option(town, false)));
    let near = options.len();
    for town in towns() {
        let option = option(town, true);
        if options[..near].iter().all(|known| known.name != option.name) {
            options.push(option);
        }
    }
    options
}

/// Which of the options a time zone is: the one that somebody has just `picked`, or the town that it is named after.
pub fn chosen(options: &[ZoneOption], zone: &str, picked: Option<usize>) -> Option<usize> {
    let name = town_of(zone).map(|town| format!("{}, {}", town.name, town.country));
    let is_picked = |index: &usize| options.get(*index).is_some_and(|option| option.zone == zone);
    let is_named = |option: &ZoneOption| option.zone == zone && name.as_ref().is_none_or(|name| *name == option.name);
    picked.filter(is_picked).or_else(|| options.iter().position(is_named))
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn times(start: DateTime, end: DateTime, zones: (&str, Option<&str>)) -> When {
        When::Times { start, end, time_zone: zones.0.into(), end_time_zone: zones.1.map(Into::into) }
    }

    #[test]
    fn says_what_the_clocks_show_there() {
        let now: ZonedDateTime = "2026-12-27T12:00[Europe/Berlin]".parse().unwrap();
        let region = Region::from_locale("nb-NO");
        let day = date(2026, 12, 28);
        let (ten, one) = (day.at(10, 20, 0, 0), day.at(13, 35, 0, 0));
        let words = |start, end, zones| there(&times(start, end, zones), &now, &region);
        assert_eq!(words(ten, one, ("Europe/Lisbon", None)).unwrap(), "10:20 to 13:35 Lisbon time");
        // Clocks in Oslo show the same as in Berlin.
        assert_eq!(words(ten, one, ("Europe/Oslo", None)), None);
        assert_eq!(words(ten, one, ("Europe/Oslo", Some("Europe/Lisbon"))).unwrap(), "Ends at 13:35 Lisbon time");
        assert_eq!(words(ten, one, ("Europe/Lisbon", Some("Europe/Oslo"))).unwrap(), "Starts at 10:20 Lisbon time");
        let far = words(ten, one, ("Europe/Lisbon", Some("America/New_York"))).unwrap();
        assert_eq!(far, "10:20 Lisbon time to 13:35 New York time");
        assert_eq!(words(ten, one, ("Etc/UTC", None)), None);
        let evening = words(day.at(20, 0, 0, 0), day.at(21, 0, 0, 0), ("America/New_York", None)).unwrap();
        assert_eq!(evening, "20:00 to 21:00 New York time, Monday 28 December");
    }

    #[test]
    fn a_flight_can_land_before_it_starts() {
        let day = date(2026, 12, 28);
        let mut zones = Zones { start: "Europe/Helsinki".into(), end: Some("Europe/Stockholm".into()) };
        let (starts, lands) = (day.at(8, 0, 0, 0), day.at(7, 55, 0, 0));
        assert_eq!(zones.where_it_starts(lands), day.at(8, 55, 0, 0));
        assert_eq!(zones.when(starts, lands).end(), lands);
        zones.set_start("Europe/Stockholm".into());
        assert_eq!(zones.end, None);
        assert_eq!(zones.when(starts, lands).end(), starts);
    }

    #[test]
    fn a_time_in_utc_is_edited_as_a_time_here() {
        let oslo = TimeZone::get("Europe/Oslo").unwrap();
        let day = date(2026, 12, 28);
        let utc = times(day.at(14, 0, 0, 0), day.at(17, 0, 0, 0), ("Etc/UTC", None));
        let edited = times(day.at(15, 0, 0, 0), day.at(18, 0, 0, 0), ("Europe/Oslo", None));
        assert_eq!(to_edit(utc.clone(), false, &oslo), edited);
        assert_eq!(to_edit(utc.clone(), true, &oslo), utc);
        let lisbon = times(day.at(14, 0, 0, 0), day.at(17, 0, 0, 0), ("Europe/Lisbon", None));
        assert_eq!(to_edit(lisbon.clone(), false, &oslo), lisbon);
    }

    #[test]
    fn offers_every_town_and_keeps_the_one_that_was_picked() {
        let oslo = TimeZone::get("Europe/Oslo").unwrap();
        let zones = Zones { start: "Asia/Calcutta".into(), end: None };
        let options = zone_options(&zones, &oslo, "2026-12-27T12:00:00Z".parse().unwrap());
        assert_eq!(options[0].name, "Calcutta");
        assert!(options.iter().filter(|option| !option.is_deep).count() < 45);
        let at = |name: &str| options.iter().position(|option| option.name == name);
        assert_eq!(chosen(&options, "Asia/Kolkata", None), at("Kolkata, India"));
        assert_eq!(chosen(&options, "Asia/Kolkata", at("Jaipur, India")), at("Jaipur, India"));
        assert_eq!(chosen(&options, "Europe/Lisbon", at("Jaipur, India")), at("Lisbon, Portugal"));
        assert_eq!(chosen(&options, "Asia/Calcutta", None), Some(0));
        let mut names: Vec<_> = options.iter().map(|option| &option.name).collect();
        names.sort();
        let all = names.len();
        names.dedup();
        assert_eq!(names.len(), all, "a town is there twice");
    }
}
