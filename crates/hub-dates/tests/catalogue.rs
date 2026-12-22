//! Compares the rules of the catalogue with the holidays governments published, which come from another source.

use hub_dates::{catalogue, check_rule, holidays, rule_days, time_zone};
use jiff::{ToSpan, civil::date};

/// Catalogue id, country, the holiday's English name there, and whose clocks to use.
const PUBLISHED: &[(&str, &str, &str, &str)] = &[
    ("good-friday", "DK", "Good Friday", "Europe/Copenhagen"),
    ("ascension", "DK", "Ascension Day", "Europe/Copenhagen"),
    ("whit-monday", "DK", "Pentecost Monday", "Europe/Copenhagen"),
    ("clean-monday", "GR", "Green Monday", "Europe/Athens"),
    ("orthodox-good-friday", "GR", "Good Friday", "Europe/Athens"),
    ("rosh-hashanah", "IL", "Rosh Hashanah", "Asia/Jerusalem"),
    ("yom-kippur", "IL", "Yom Kippur", "Asia/Jerusalem"),
    ("sukkot", "IL", "Sukkot", "Asia/Jerusalem"),
    ("passover", "IL", "Pesach", "Asia/Jerusalem"),
    ("shavuot", "IL", "Shavuot", "Asia/Jerusalem"),
    ("lunar-new-year", "SG", "Chinese New Year", "Asia/Singapore"),
    ("dragon-boat", "CN", "Dragon Boat Festival", "Asia/Shanghai"),
    ("mid-autumn", "CN", "Mid-Autumn Festival", "Asia/Shanghai"),
    ("seollal", "KR", "Korean New Year", "Asia/Seoul"),
    ("chuseok", "KR", "Chuseok", "Asia/Seoul"),
    ("diwali", "IN", "Diwali", "Asia/Kolkata"),
    ("vesak", "LK", "Vesak Full Moon Poya Day", "Asia/Colombo"),
    ("nowruz", "IR", "Nowruz", "Asia/Tehran"),
    ("enkutatash", "ET", "Ethiopian New Year", "Africa/Addis_Ababa"),
    ("meskel", "ET", "Finding of True Cross", "Africa/Addis_Ababa"),
    ("thanksgiving", "US", "Thanksgiving Day", "America/New_York"),
];

#[test]
fn special_days_match_published_holidays() {
    let mut wrong = Vec::new();
    for (id, country, name, zone) in PUBLISHED {
        let rule = &catalogue::get(id).unwrap().rule;
        let zone = time_zone(zone).unwrap();
        let mut compared = 0;
        for year in 2024..=2036 {
            let (from, to) = (date(year, 1, 1), date(year + 1, 1, 1));
            // Two holidays on one day are written with a semicolon, and several days of one feast repeat its name.
            let published = holidays::between(country, None, from, to)
                .into_iter()
                .find(|holiday| holiday.english_name.split("; ").any(|part| part.replace(" (estimated)", "") == *name));
            let Some(published) = published else { continue };
            compared += 1;
            let ours: Vec<_> = rule_days(rule, from, to, &zone).iter().map(|found| found.day).collect();
            // Countries disagree about the full moon of Vesak by a day.
            let off = if *id == "vesak" { 1 } else { 0 };
            if !ours.iter().any(|day| (*day - published.day).get_days().abs() <= off) {
                wrong.push(format!("{id}: {ours:?}, published {}", published.day));
            }
        }
        assert!(compared >= 2, "nothing to compare {id} with");
        println!("{id}: {compared} years compared");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn islamic_days_are_at_most_a_day_off() {
    for (id, name) in [("eid-al-fitr", "Eid al-Fitr"), ("eid-al-adha", "Eid al-Adha")] {
        for holiday in holidays::between("TR", None, date(2024, 1, 1), date(2031, 1, 1)) {
            if !holiday.english_name.starts_with(name) {
                continue;
            }
            // Turkey takes three or four days off. Ours has to touch them, give or take a day.
            let near = (holiday.day.saturating_sub(5.days()), holiday.day.saturating_add(2.days()));
            let rule = &catalogue::get(id).unwrap().rule;
            let found = rule_days(rule, near.0, near.1, &time_zone("Europe/Istanbul").unwrap());
            assert_eq!(found.len(), 1, "{id} near {}", holiday.day);
        }
    }
}

#[test]
fn every_rule_is_valid_and_happens() {
    let zone = time_zone("Europe/Copenhagen").unwrap();
    for special in catalogue::all() {
        check_rule(&special.rule).unwrap();
        let info = special.info(date(2026, 12, 22), &zone);
        assert!(info.next.len() >= if special.id == "leap-day" { 1 } else { 3 }, "{}: {:?}", special.id, info.next);
        assert_eq!(catalogue::all().iter().filter(|other| other.id == special.id).count(), 1, "{}", special.id);
    }
}
