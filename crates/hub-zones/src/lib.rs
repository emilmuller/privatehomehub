//! Which time zone a town is in. People know a time zone by its towns, such as Lisbon, and not by its name.
//!
//! The towns are from [GeoNames](https://www.geonames.org), CC BY 4.0. `data/make.py` puts them together.

use std::{collections::HashMap, sync::LazyLock};

use jiff::{Timestamp, civil::DateTime, tz::TimeZone};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Town {
    pub name: &'static str,
    pub country: &'static str,
    /// Such as `Europe/Lisbon`.
    pub zone: &'static str,
}

/// All large towns of the world and those that time zones are named after, with the largest one first.
pub fn towns() -> &'static [Town] {
    static TOWNS: LazyLock<Vec<Town>> = LazyLock::new(|| {
        let read = |line: &'static str| {
            let mut parts = line.split('\t');
            Some(Town { name: parts.next()?, country: parts.next()?, zone: parts.next()? })
        };
        include_str!("../data/towns.tsv").lines().filter_map(read).collect()
    });
    &TOWNS
}

/// The town that a time zone is named after, or the largest one there. `None` for what is no place, such as `UTC`.
pub fn town_of(zone: &str) -> Option<&'static Town> {
    static OF_ZONE: LazyLock<HashMap<&str, &Town>> = LazyLock::new(|| {
        let mut found: HashMap<&str, &Town> = HashMap::new();
        for town in towns() {
            let known = found.entry(town.zone).or_insert(town);
            if town.name == last_part(town.zone) {
                *known = town;
            }
        }
        found
    });
    OF_ZONE.get(zone).copied()
}

/// What to call a time zone, such as `Lisbon`. One without a town that is known here keeps its name, such as `UTC`.
pub fn name_of(zone: &str) -> String {
    town_of(zone).map_or_else(|| last_part(zone), |town| town.name.to_owned())
}

fn last_part(zone: &str) -> String {
    zone.rsplit('/').next().unwrap_or(zone).replace('_', " ")
}

/// Whether clocks in both show the same at that time. Many time zones do, such as those of Oslo and Berlin.
pub fn show_the_same(zone: &str, other: &TimeZone, at: DateTime) -> bool {
    let Ok(zone) = TimeZone::get(zone) else { return false };
    let Ok(moment) = zone.to_timestamp(at) else { return false };
    zone.to_offset(moment) == other.to_offset(moment)
}

/// The largest town for every time that clocks somewhere in the world show at that moment, from west to east. With how many
/// minutes the clocks there are ahead of those in UTC.
pub fn around_the_world(at: Timestamp) -> Vec<(&'static Town, i32)> {
    let mut found: Vec<(&Town, i32)> = Vec::new();
    for town in towns() {
        let Ok(zone) = TimeZone::get(town.zone) else { continue };
        let ahead = zone.to_offset(at).seconds() / 60;
        if found.iter().all(|(_, known)| *known != ahead) {
            found.push((town, ahead));
        }
    }
    found.sort_by_key(|(_, ahead)| *ahead);
    found
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn every_town_has_a_time_zone_that_exists() {
        assert!(towns().len() > 2_000);
        let unknown: Vec<_> = towns().iter().filter(|town| TimeZone::get(town.zone).is_err()).collect();
        assert!(unknown.is_empty(), "{unknown:?}");
    }

    #[test]
    fn a_time_zone_is_called_like_its_town() {
        assert_eq!(name_of("Europe/Lisbon"), "Lisbon");
        assert_eq!(name_of("America/New_York"), "New York");
        // Not Mumbai, although that is larger.
        assert_eq!(town_of("Asia/Kolkata").unwrap().name, "Kolkata");
        // An old name that is still in many calendars.
        assert_eq!(name_of("Asia/Calcutta"), "Calcutta");
        assert_eq!(name_of("Etc/UTC"), "UTC");
        assert_eq!(town_of("Etc/UTC"), None);
    }

    #[test]
    fn the_clocks_of_many_time_zones_show_the_same() {
        let berlin = TimeZone::get("Europe/Berlin").unwrap();
        let noon = date(2026, 12, 27).at(12, 0, 0, 0);
        assert!(show_the_same("Europe/Oslo", &berlin, noon));
        assert!(!show_the_same("Europe/Lisbon", &berlin, noon));
        // Lagos has no summer time.
        assert!(show_the_same("Africa/Lagos", &berlin, noon));
        assert!(!show_the_same("Africa/Lagos", &berlin, date(2026, 7, 1).at(12, 0, 0, 0)));
    }

    #[test]
    fn goes_around_the_world_from_west_to_east() {
        let found = around_the_world("2026-12-27T12:00:00Z".parse().unwrap());
        let names: Vec<&str> = found.iter().map(|(town, _)| town.name).collect();
        assert!(found.is_sorted_by_key(|(_, ahead)| *ahead));
        for name in ["Los Angeles", "New York", "London", "Mumbai", "Sydney"] {
            assert!(names.contains(&name), "{name} isn't in {names:?}");
        }
        assert!((30..45).contains(&names.len()), "{names:?}");
    }
}
