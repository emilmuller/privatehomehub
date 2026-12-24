//! The days when the sun turns around, stays up or stays away, and the biggest full moon of the year.

use hub_dates::{moon_phases, sun_on, sun_turn};
use hub_protocol::{
    calendar::{MoonPhase, SunTurn},
    weather::SunDay,
};
use jiff::{SignedDuration, Timestamp, ToSpan, civil::Date};

use crate::{
    Body, Kind, Moment, Place, SkyEvent, Target, compass,
    night::{Night, noon},
    words::{clock, hint},
};

pub fn between(from: Date, to: Date, place: &Place) -> Vec<SkyEvent> {
    let years = from.year()..=to.year();
    let mut found: Vec<_> = years.clone().flat_map(|year| turns(year, place)).collect();
    found.extend(years.flat_map(|year| full_moons(year, place)));
    found.retain(|event| (from..to).contains(&place.day(event.best)));
    for day in from.series(1.day()).take_while(|day| *day < to) {
        found.extend(first_and_last_sun(day, place));
        found.extend(no_shadow(day, place));
    }
    found
}

fn sun(day: Date, place: &Place) -> SunDay {
    sun_on(day, &place.zone, place.latitude, place.longitude)
}

fn long(day: SunDay) -> SignedDuration {
    match day {
        SunDay::Rises { rise, set } => set.duration_since(rise),
        SunDay::StaysUp => SignedDuration::from_hours(24),
        SunDay::StaysDown => SignedDuration::ZERO,
    }
}

/// A moment on a day that says something about all of it.
fn of_day(title: &str, icon: &'static str, best: Timestamp, words: String) -> SkyEvent {
    let (title, shows) = (title.into(), vec![Target::Body(Body::Sun)]);
    SkyEvent {
        kind: Kind::Sun,
        title,
        icon,
        is_big: false,
        from: best,
        until: best,
        best,
        moment: None,
        hint: String::new(),
        words,
        shows,
    }
}

fn turns(year: i16, place: &Place) -> Vec<SkyEvent> {
    let turns = [
        (SunTurn::MarchEquinox, "Spring equinox", "Autumn equinox"),
        (SunTurn::JuneSolstice, "Summer solstice", "Winter solstice"),
        (SunTurn::SeptemberEquinox, "Autumn equinox", "Spring equinox"),
        (SunTurn::DecemberSolstice, "Winter solstice", "Summer solstice"),
    ];
    let found = turns.into_iter().filter_map(|(turn, north, south)| {
        let at = sun_turn(year, turn)?;
        let title = if place.latitude >= 0. { north } else { south };
        let day = sun(place.day(at), place);
        let minutes = long(day).as_mins();
        let hours = format!("{} h {} min of daylight", minutes / 60, minutes % 60);
        let words = match (day, title) {
            (SunDay::StaysUp, "Summer solstice") => "Midway through the midnight sun.".into(),
            (SunDay::StaysDown, "Winter solstice") => "Midway through the polar night.".into(),
            (_, "Summer solstice") => format!("Longest day of the year: {hours}."),
            (_, "Winter solstice") => format!("Shortest day of the year: {hours}."),
            _ => "Day and night are about the same length.".into(),
        };
        Some(SkyEvent { moment: Some(at), ..of_day(title, "🌞", at, words) })
    });
    found.collect()
}

/// Far north and far south, the day the sun comes back is a feast.
fn first_and_last_sun(day: Date, place: &Place) -> Option<SkyEvent> {
    // It is the same all year round where nobody needs to look.
    if place.latitude.abs() < 60. {
        return None;
    }
    let (before, today) = (sun(day.saturating_sub(1.day()), place), sun(day, place));
    let middle = noon(day, place);
    let is_change = std::mem::discriminant(&before) != std::mem::discriminant(&today);
    let ends = |state: SunDay| {
        let days = (1..200).map(|ahead| day.saturating_add(ahead.days()));
        days.into_iter().find(|day| sun(*day, place) != state).map(|day| day.strftime("%-d %B").to_string())
    };
    match (before, today) {
        _ if !is_change => None,
        (SunDay::StaysDown, SunDay::Rises { rise, set }) => {
            let words =
                format!("First sunrise at {}, sunset at {}.", clock(rise, &place.zone), clock(set, &place.zone));
            Some(of_day("Polar night ends", "🌅", middle, words))
        }
        (SunDay::StaysUp, SunDay::Rises { set, .. }) => {
            Some(of_day("Midnight sun ends", "🌅", middle, format!("First sunset at {}.", clock(set, &place.zone))))
        }
        (_, SunDay::StaysDown) => {
            let until = ends(today).map(|day| format!("Next sunrise on {day}.")).unwrap_or_default();
            Some(of_day("Polar night starts", "🌌", middle, until))
        }
        (_, SunDay::StaysUp) => {
            let until = ends(today).map(|day| format!("Next sunset on {day}.")).unwrap_or_default();
            Some(of_day("Midnight sun starts", "🌞", middle, until))
        }
        _ => None,
    }
}

/// Between the tropics the sun stands straight above on two days of the year.
fn no_shadow(day: Date, place: &Place) -> Option<SkyEvent> {
    if place.latitude.abs() > 23.5 {
        return None;
    }
    let off = |day| {
        let noon = noon(day, place);
        (Moment::new(noon).position(Body::Sun).at.declination.to_degrees() - place.latitude, noon)
    };
    let ((before, _), (today, noon), (after, _)) =
        (off(day.saturating_sub(1.day())), off(day), off(day.saturating_add(1.day())));
    // The day on which it comes closest, out of the two around the moment.
    let is_closest = (before.signum() != today.signum() && today.abs() <= before.abs())
        || (after.signum() != today.signum() && today.abs() < after.abs());
    if !is_closest || today.abs() > 0.5 {
        return None;
    }
    // Clocks and the sun disagree by up to a quarter of an hour.
    let minutes = (-30..=30).map(|minute| noon + SignedDuration::from_mins(minute));
    let highest = minutes.max_by(|a, b| place.view(*a).sun().total_cmp(&place.view(*b).sun()))?;
    let words =
        format!("The sun is directly overhead at {}, so upright objects cast no shadow.", clock(highest, &place.zone));
    Some(of_day("Zero shadow day", "🌞", highest, words))
}

fn full_moons(year: i16, place: &Place) -> Vec<SkyEvent> {
    let all: Vec<_> =
        moon_phases(year, MoonPhase::Full).into_iter().filter(|at| place.day(*at).year() == year).collect();
    let distance = |at: Timestamp| Moment::new(at).position(Body::Moon).distance;
    let near = all.iter().copied().min_by(|a, b| distance(*a).total_cmp(&distance(*b)));
    let far = all.iter().copied().map(distance).fold(0., f64::max);
    let mut found = vec![];
    if let Some(near) = near {
        let bigger = ((far / distance(near) - 1.) * 100.).round();
        let words = format!("The biggest full moon of {year}, {bigger}% wider than the smallest.");
        found.extend(full_moon(near, "Supermoon".into(), words, place));
    }
    for pair in all.windows(2) {
        let (first, second) = (place.day(pair[0]), place.day(pair[1]));
        if first.month() == second.month() {
            let words = format!("The second full moon in {}.", second.strftime("%B"));
            found.extend(full_moon(pair[1], "Blue moon".into(), words, place));
        }
    }
    found
}

/// In the evening of the day that calendars show it on, from when it rises.
fn full_moon(at: Timestamp, title: String, words: String, place: &Place) -> Option<SkyEvent> {
    let night = Night::of(place.day(at), place);
    let up = night.steps.iter().filter(|step| night.direction(step, Body::Moon).height > 0. && step.sun < 6.);
    let up: Vec<_> = up.collect();
    let (first, last) = (up.first()?, up.last()?);
    let rises = night.direction(first, Body::Moon);
    // Otherwise it is up already when it gets dark.
    let hint = if rises.height < 4. {
        format!("Moonrise around {} in the {}", clock(first.at, &place.zone), compass(rises.azimuth))
    } else {
        hint(rises, first.at, &place.zone)
    };
    // The first hour, when it is low and looks even bigger.
    let best = up.iter().find(|step| night.direction(step, Body::Moon).height > 4.).unwrap_or(first);
    Some(SkyEvent {
        kind: Kind::Moon,
        title,
        icon: "🌕",
        is_big: false,
        from: first.at,
        until: last.at,
        best: best.at,
        moment: None,
        hint,
        words,
        shows: vec![Target::Body(Body::Moon)],
    })
}
