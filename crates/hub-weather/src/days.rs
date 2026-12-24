//! Makes days out of hours.

use std::collections::{BTreeMap, HashMap};

use hub_protocol::weather::{Conditions, Sky, Strength, WeatherDay, WeatherHour};
use jiff::{SignedDuration, civil::Date, tz::TimeZone};

/// So much of a day has to be known to say what it will be like.
const ENOUGH: u32 = 12;

/// The days these hours are about. Today counts however little of it is left.
pub fn days(hours: &[WeatherHour], zone: &TimeZone, today: Date) -> Vec<WeatherDay> {
    let mut by_day: BTreeMap<Date, Vec<(&WeatherHour, i8)>> = BTreeMap::new();
    for hour in hours {
        // Six hours can lie across midnight. They belong to where most of them are.
        let middle = zone.to_datetime(hour.from + SignedDuration::from_mins(i64::from(hour.hours) * 30));
        by_day.entry(middle.date()).or_default().push((hour, middle.hour()));
    }
    let known = |parts: &[(&WeatherHour, i8)]| parts.iter().map(|(hour, _)| u32::from(hour.hours)).sum::<u32>();
    let days = by_day.into_iter().filter(|(day, parts)| *day == today || known(parts) >= ENOUGH);
    days.map(|(day, parts)| whole_day(day, &parts)).collect()
}

fn whole_day(day: Date, parts: &[(&WeatherHour, i8)]) -> WeatherDay {
    let hours = || parts.iter().map(|(hour, _)| *hour);
    let lowest = |hour: &WeatherHour| hour.range.map_or(hour.temperature, |range| range.0.min(hour.temperature));
    let highest = |hour: &WeatherHour| hour.range.map_or(hour.temperature, |range| range.1.max(hour.temperature));
    // People ask what a day is like for when they are up.
    let awake: Vec<&WeatherHour> = parts.iter().filter(|(_, at)| (7..22).contains(at)).map(|(hour, _)| *hour).collect();
    let awake = if awake.is_empty() { hours().collect() } else { awake };
    WeatherDay {
        day,
        sky: overall(&awake),
        low: hours().map(lowest).fold(f64::INFINITY, f64::min),
        high: hours().map(highest).fold(f64::NEG_INFINITY, f64::max),
        precipitation: (hours().map(|hour| hour.precipitation).sum::<f64>() * 10.0).round() / 10.0,
        wind: hours().map(|hour| hour.wind).fold(0.0, f64::max),
    }
}

/// One picture for several hours: what falls if it is worth mentioning, and otherwise how the sky is most of the time.
fn overall(hours: &[&WeatherHour]) -> Conditions {
    let long = |hours: &mut dyn Iterator<Item = &&WeatherHour>| hours.map(|hour| u32::from(hour.hours)).sum::<u32>();
    let fallen: f64 = hours.iter().map(|hour| hour.precipitation).sum();
    let wet = long(&mut hours.iter().filter(|hour| hour.sky.is_wet()));
    let is_wet = wet > 0 && (fallen >= 0.5 || wet * 3 >= long(&mut hours.iter()));
    let counted: Vec<_> = hours.iter().filter(|hour| hour.sky.is_wet() == is_wet).collect();

    let mut kinds: HashMap<Sky, f64> = HashMap::new();
    for hour in &counted {
        // An hour of heavy rain says more about a day than an hour of drizzle.
        let weight = if is_wet { 0.1 * f64::from(hour.hours) + hour.precipitation } else { f64::from(hour.hours) };
        *kinds.entry(hour.sky.kind).or_default() += weight;
    }
    let kind = kinds.into_iter().max_by(|a, b| a.1.total_cmp(&b.1).then((a.0 as u8).cmp(&(b.0 as u8))));
    let kind = kind.map_or(Sky::Cloudy, |(kind, _)| kind);
    let strength = match fallen / f64::from(wet.max(1)) {
        _ if !is_wet => Strength::Normal,
        each_hour if each_hour < 0.5 => Strength::Light,
        each_hour if each_hour < 2.0 => Strength::Normal,
        _ => Strength::Heavy,
    };
    Conditions {
        kind,
        strength,
        showers: is_wet && counted.iter().filter(|hour| hour.sky.showers).count() * 2 > counted.len(),
        thunder: is_wet && counted.iter().any(|hour| hour.sky.thunder),
    }
}

#[cfg(test)]
mod tests {
    use jiff::{Timestamp, civil::date};

    use super::*;

    fn hour(from: &str, hours: u8, kind: Sky, temperature: f64, precipitation: f64) -> WeatherHour {
        let wet = matches!(kind, Sky::Rain | Sky::Snow);
        WeatherHour {
            from: from.parse::<Timestamp>().unwrap(),
            hours,
            sky: Conditions { kind, strength: Strength::Light, showers: false, thunder: wet && precipitation > 5.0 },
            night: false,
            temperature,
            precipitation,
            chance: None,
            wind: 3.0,
            gusts: None,
            wind_from: None,
            clouds: 0.5,
            layers: None,
            humidity: None,
            uv: None,
            range: (hours == 6).then_some((temperature - 2.0, temperature + 2.0)),
        }
    }

    #[test]
    fn hours_become_days_by_the_clocks_of_the_place() {
        let hours = [
            hour("2026-12-23T20:00:00Z", 1, Sky::Cloudy, 1.0, 0.0),
            // Already the next day in Oslo.
            hour("2026-12-23T23:00:00Z", 1, Sky::Rain, 4.0, 0.2),
            hour("2026-12-24T00:00:00Z", 6, Sky::Clear, -4.0, 0.0),
            hour("2026-12-24T06:00:00Z", 6, Sky::Clear, 0.0, 0.0),
            hour("2026-12-24T12:00:00Z", 6, Sky::Snow, -1.0, 6.0),
            hour("2026-12-24T18:00:00Z", 6, Sky::Cloudy, -3.0, 0.0),
            // Too little to say anything about this day.
            hour("2026-12-25T00:00:00Z", 6, Sky::Clear, -9.0, 0.0),
        ];
        let days = days(&hours, &TimeZone::get("Europe/Oslo").unwrap(), date(2026, 12, 23));
        assert_eq!(days.iter().map(|day| day.day).collect::<Vec<_>>(), [date(2026, 12, 23), date(2026, 12, 24)]);
        let christmas = &days[1];
        assert_eq!((christmas.low, christmas.high, christmas.precipitation), (-6.0, 4.0, 6.2));
        assert_eq!((christmas.sky.kind, christmas.sky.strength), (Sky::Snow, Strength::Normal));
        assert!(christmas.sky.thunder);
    }

    #[test]
    fn a_few_drops_do_not_make_a_rainy_day() {
        let hours = [
            hour("2026-07-01T06:00:00Z", 6, Sky::Clear, 20.0, 0.0),
            hour("2026-07-01T12:00:00Z", 1, Sky::Rain, 20.0, 0.1),
            hour("2026-07-01T13:00:00Z", 6, Sky::Clear, 20.0, 0.0),
        ];
        assert_eq!(days(&hours, &TimeZone::UTC, date(2026, 7, 1))[0].sky.kind, Sky::Clear);
    }
}
