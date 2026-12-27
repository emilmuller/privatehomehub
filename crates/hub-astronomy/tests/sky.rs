//! What is expected here comes from another program, astronomy-engine 2.1, and from the calendar for 2027 of the
//! International Meteor Organization.

use hub_astronomy::{Body, Kind, Place, SkyEvent, View, between};
use hub_words::Region;
use jiff::{Timestamp, civil::Date, tz::TimeZone};

fn place(latitude: f64, longitude: f64, zone: &str) -> Place {
    Place { latitude, longitude, zone: TimeZone::get(zone).unwrap(), region: Region::of_country(None) }
}

fn oslo() -> Place {
    place(59.91, 10.75, "Europe/Oslo")
}

fn seen(from: &str, to: &str, place: &Place) -> Vec<SkyEvent> {
    between(from.parse().unwrap(), to.parse().unwrap(), place)
}

/// The one with these words in its title.
#[track_caller]
fn find<'a>(events: &'a [SkyEvent], title: &str) -> &'a SkyEvent {
    let titles: Vec<_> = events.iter().map(|event| &event.title).collect();
    events.iter().find(|event| event.title.contains(title)).unwrap_or_else(|| panic!("no {title} in {titles:?}"))
}

/// In minutes, on the clocks of the place.
#[track_caller]
fn at(place: &Place, moment: Timestamp, expected: &str) {
    let off = place.zone.to_timestamp(expected.parse().unwrap()).unwrap().duration_since(moment);
    assert!(off.as_secs().abs() <= 90, "{expected} and not {}", place.zone.to_datetime(moment));
}

#[test]
fn everything_is_where_it_should_be() {
    use Body::*;
    // Right ascension in hours, declination, distance in millions of kilometers, azimuth and height.
    let expected = [
        ("2026-08-12T17:30:00Z", Sun, 9.4957, 14.8027, 151.586, 279.243, 11.781),
        ("2026-08-12T17:30:00Z", Moon, 9.4767, 14.8459, 0.365_592, 279.506, 11.678),
        ("2026-08-12T17:30:00Z", Mars, 6.0662, 23.6876, 291.243, 326.933, -1.213),
        ("2026-08-12T17:30:00Z", Jupiter, 8.8085, 18.3368, 940.077, 289.738, 9.834),
        ("2027-01-15T04:00:00Z", Moon, 0.8895, 9.5622, 0.388_116, 351.376, -20.219),
        ("2027-01-15T04:00:00Z", Venus, 16.4715, -18.5226, 113.834, 123.092, -2.935),
        ("2031-05-03T21:00:00Z", Moon, 11.9176, -5.2084, 0.379_267, 189.370, 24.531),
        ("2031-05-03T21:00:00Z", Mercury, 1.0923, 3.7759, 127.493, 349.932, -25.915),
        ("2031-05-03T21:00:00Z", Saturn, 4.4702, 20.2111, 1488.185, 305.701, 3.543),
    ];
    for (moment, body, ascension, declination, distance, azimuth, height) in expected {
        let view = View::new(moment.parse().unwrap(), 59.91, 10.75);
        let (position, direction) = (view.position(body), view.look_at(body));
        let off = [
            (position.at.ascension.to_degrees() / 15. - ascension) * 15.,
            position.at.declination.to_degrees() - declination,
            direction.azimuth - azimuth,
            direction.height - height,
        ];
        assert!(off.iter().all(|off| off.abs() < 0.02), "{body:?} at {moment}: {off:?}");
        assert!((position.distance / distance / 1e6 - 1.).abs() < 2e-4, "{body:?} at {moment}");
    }
}

#[test]
fn eclipses_depend_on_where_you_are() {
    let here = oslo();
    let events = seen("2026-08-01", "2026-09-01", &here);
    let sun = find(&events, "Partial solar eclipse");
    at(&here, sun.from, "2026-08-12T19:02");
    at(&here, sun.best, "2026-08-12T19:56");
    at(&here, sun.until, "2026-08-12T20:49");
    assert_eq!(sun.hint, "Low in the west around 19:57");
    assert_eq!(sun.words, "The moon covers 83% of the sun. Use eclipse glasses.");
    let moon = find(&events, "Partial lunar eclipse");
    at(&here, moon.from, "2026-08-28T04:33");
    assert!(moon.words.contains("96%") && moon.words.contains("sets before it ends"), "{}", moon.words);

    let sydney = place(-33.87, 151.21, "Australia/Sydney");
    let events = seen("2028-07-01", "2028-08-01", &sydney);
    at(&sydney, find(&events, "Total solar eclipse").best, "2028-07-22T14:02");
    // The same one is not to be seen from here.
    assert!(!seen("2028-07-20", "2028-07-25", &here).iter().any(|event| event.kind == Kind::Eclipse));

    let events = seen("2028-12-31", "2029-01-01", &here);
    let total = find(&events, "Total lunar eclipse");
    at(&here, total.from, "2028-12-31T16:07");
    assert_eq!(total.words, "Total from 17:17 to 18:27, when the moon turns dark red.");
}

#[test]
fn planets_meet_and_shine() {
    let here = oslo();
    let events = seen("2027-02-01", "2027-03-01", &here);
    for (planet, night) in [("Jupiter", "2027-02-11"), ("Mars", "2027-02-20")] {
        let found = find(&events, &format!("{planet} at its brightest"));
        assert_eq!(here.zone.to_datetime(found.best).date(), night.parse::<Date>().unwrap());
    }
    // Venus passes Jupiter at a degree and a half.
    let events = seen("2026-06-01", "2026-07-01", &here);
    let meeting = find(&events, "near Jupiter");
    assert_eq!(meeting.title, "Venus near Jupiter");
    assert_eq!(here.zone.to_datetime(meeting.best).date(), "2026-06-09".parse::<Date>().unwrap());

    // Mars went behind the moon, as people in New York saw it.
    let new_york = place(40.71, -74., "America/New_York");
    let events = seen("2025-01-13", "2025-01-14", &new_york);
    let covered = find(&events, "Moon covers Mars");
    assert!(covered.words.contains("at 21:21 and reappears at 22:36"), "{}", covered.words);
    assert!(!events.iter().any(|event| event.title == "Moon near Mars"));
}

#[test]
fn meteor_showers_come_when_they_should() {
    let here = oslo();
    let count = |events: &[SkyEvent], name: &str| -> u32 {
        let words = &find(events, name).words;
        words.split(' ').find_map(|word| word.parse().ok()).unwrap_or_else(|| panic!("{words}"))
    };
    // The moon is almost full a year later.
    let (dark, bright) = (seen("2026-12-10", "2026-12-20", &here), seen("2027-12-10", "2027-12-20", &here));
    assert!(count(&dark, "Geminid") > 2 * count(&bright, "Geminid"));
    assert!(find(&bright, "Geminid").words.contains("Moonlight"));
    // It is in the night to the 13th of August that most of them fall, but where the sun hardly sets nobody sees them.
    let perseids = seen("2027-08-01", "2027-08-31", &here);
    let day = here.zone.to_datetime(find(&perseids, "Perseid").best).date();
    assert_eq!(day, "2027-08-13".parse::<Date>().unwrap());
    let north = place(69.65, 18.96, "Europe/Oslo");
    assert!(!seen("2027-08-01", "2027-08-31", &north).iter().any(|event| event.kind == Kind::Meteors));
}

#[test]
fn the_sun_does_what_it_does_there() {
    let days = |place: &Place, title: &str| -> Vec<String> {
        let events = seen("2027-01-01", "2028-01-01", place);
        let found = events.iter().filter(|event| event.title == title);
        found.map(|event| place.zone.to_datetime(event.best).date().to_string()).collect()
    };
    let north = place(69.65, 18.96, "Europe/Oslo");
    assert_eq!(days(&north, "Polar night ends"), ["2027-01-15"]);
    assert_eq!(days(&north, "Midnight sun starts"), ["2027-05-18"]);
    assert_eq!(days(&oslo(), "Polar night ends"), [""; 0]);
    // In Hawaii they call it Lāhainā noon.
    let maui = place(20.88, -156.68, "Pacific/Honolulu");
    assert_eq!(days(&maui, "Zero shadow day"), ["2027-05-24", "2027-07-18"]);
    assert_eq!(days(&oslo(), "Winter solstice"), ["2027-12-22"]);
    assert_eq!(days(&place(-33.87, 151.21, "Australia/Sydney"), "Summer solstice"), ["2027-12-22"]);
}

#[test]
fn it_makes_sense_everywhere_on_earth() {
    for (latitude, longitude, zone) in [
        (90., 0., "UTC"),
        (-90., 0., "Antarctica/McMurdo"),
        (78.2, 15.6, "Arctic/Longyearbyen"),
        (0., -78.5, "America/Guayaquil"),
        (1.9, -157.4, "Pacific/Kiritimati"),
        (-17.7, 178.1, "Pacific/Fiji"),
        (28.6, 77.2, "Asia/Kolkata"),
    ] {
        let here = place(latitude, longitude, zone);
        // Month by month it is the same as all at once.
        let (all, first) = (seen("2027-03-01", "2027-05-01", &here), seen("2027-03-01", "2027-04-01", &here));
        let both: Vec<_> = first.into_iter().chain(seen("2027-04-01", "2027-05-01", &here)).collect();
        assert_eq!(all.len(), both.len(), "{zone}");
        for event in all {
            assert!(event.from <= event.best && event.best <= event.until, "{event:?}");
            assert!(event.until.duration_since(event.from).as_hours() < 24, "{event:?}");
            assert!(!event.title.is_empty() && !event.shows.is_empty() && both.contains(&event), "{event:?}");
        }
    }
}
