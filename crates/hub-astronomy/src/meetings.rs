//! Planets close to each other or to the moon, and when each is at its best.

use std::f64::consts::{PI, TAU};

use hub_words::listed;
use jiff::{SignedDuration, Timestamp, ToSpan, civil::Date};

use crate::{
    Body, Kind, Moment, Place, SkyEvent, Target, half_width,
    night::{Night, Step, noon},
    words::{clock, hint},
};

pub fn between(from: Date, to: Date, place: &Place) -> Vec<SkyEvent> {
    // One more on each side, to know which night is the best.
    let (first, last) = (from.saturating_sub(2.days()), to.saturating_add(2.days()));
    let nights: Vec<_> =
        first.series(1.day()).take_while(|day| *day <= last).map(|day| Night::of(day, place)).collect();
    let mut found = with_the_moon(&nights, place);
    let covered = behind_the_moon(&nights, place);
    // One that disappears is beside the moon before and after that.
    found.retain(|beside| {
        !covered.iter().any(|it| {
            it.from < beside.until
                && beside.from < it.until
                && beside.shows.len() == 2
                && it.shows[1] == beside.shows[1]
        })
    });
    found.extend(covered);
    found.extend(of_two_planets(&nights, place));
    found.extend(at_their_brightest(&nights, place));
    found.extend(near_the_sun(from, to, place));
    found
}

/// How dark it has to be to see it, as the height of the sun.
fn needs(body: Body) -> f64 {
    match body {
        Body::Sun | Body::Moon => 0.,
        Body::Venus => -3.,
        Body::Jupiter => -5.,
        Body::Mercury => -7.,
        Body::Mars | Body::Saturn => -8.,
    }
}

/// When two can be seen together in a night, and how close they are then.
struct Together<'a> {
    first: &'a Step,
    best: &'a Step,
    last: &'a Step,
    /// In degrees.
    apart: f64,
}

fn together<'a>(night: &'a Night, a: Body, b: Body) -> Option<Together<'a>> {
    let seen = night.steps.iter().filter(|step| step.sun < needs(a).min(needs(b)));
    let seen = seen.filter_map(|step| {
        let height = night.direction(step, a).height.min(night.direction(step, b).height);
        (height > 5.).then_some((step, height))
    });
    let seen: Vec<_> = seen.collect();
    let highest = seen.iter().map(|(_, height)| *height).fold(0., f64::max);
    // The first time they are easy to see, because most people are up in the evening and not at four.
    let best = seen.iter().find(|(_, height)| *height >= (highest - 1.).min(20.))?.0;
    let apart = night.position(best, a).at.apart(night.position(best, b).at).to_degrees();
    Some(Together { first: seen.first()?.0, best, last: seen.last()?.0, apart })
}

/// The nights in which two are closer than in those around it.
fn closest<'a>(nights: &'a [Night], a: Body, b: Body, limit: f64) -> Vec<Together<'a>> {
    let all: Vec<_> =
        nights.iter().map(|night| night.may_meet(a, b, limit).then(|| together(night, a, b)).flatten()).collect();
    let apart = |index: usize| all[index].as_ref().map_or(f64::MAX, |found| found.apart);
    let best = (1..nights.len().saturating_sub(1))
        .filter(|index| apart(*index) < limit && apart(*index) < apart(index - 1) && apart(*index) <= apart(index + 1));
    let best: Vec<_> = best.collect();
    let mut all: Vec<_> = all.into_iter().map(Some).collect();
    best.into_iter().filter_map(|index| all[index].take().flatten()).collect()
}

fn with_the_moon(nights: &[Night], place: &Place) -> Vec<SkyEvent> {
    let mut found: Vec<(Vec<Body>, Together)> = vec![];
    for planet in Body::PLANETS {
        for together in closest(nights, Body::Moon, planet, 5.5) {
            // Several of them can be beside the moon in the same night.
            let near = |other: &Together| {
                (other.best.at.duration_since(together.best.at)).abs() < SignedDuration::from_hours(12)
            };
            match found.iter_mut().find(|(_, other)| near(other)) {
                Some((planets, _)) => planets.push(planet),
                None => found.push((vec![planet], together)),
            }
        }
    }
    let events = found.into_iter().map(|(planets, seen)| {
        let names: Vec<_> = planets.iter().map(|planet| planet.name()).collect();
        let words =
            if planets.len() == 1 { gap(seen.apart).to_owned() } else { "All of them close together".to_owned() };
        let shows = [Body::Moon].into_iter().chain(planets.iter().copied()).map(Target::Body).collect();
        event(format!("Moon near {}", listed(&names)), planets.len() > 1, &seen, words, shows, place)
    });
    events.collect()
}

fn of_two_planets(nights: &[Night], place: &Place) -> Vec<SkyEvent> {
    let pairs =
        Body::PLANETS.iter().enumerate().flat_map(|(index, a)| Body::PLANETS[index + 1..].iter().map(|b| (*a, *b)));
    let events = pairs.flat_map(|(a, b)| {
        closest(nights, a, b, 2.5).into_iter().map(move |seen| {
            // The one that is easier to find comes first.
            let (a, b) = if b == Body::Venus || a == Body::Mercury || b == Body::Jupiter { (b, a) } else { (a, b) };
            let words = gap(seen.apart).to_owned();
            let shows = vec![Target::Body(a), Target::Body(b)];
            event(format!("{} near {}", b.name(), a.name()), seen.apart < 1., &seen, words, shows, place)
        })
    });
    events.collect()
}

fn event(title: String, is_big: bool, seen: &Together, words: String, shows: Vec<Target>, place: &Place) -> SkyEvent {
    let (from, until, best) = (seen.first.at, seen.last.at, seen.best.at);
    let way = shows.first().map(|first| hint(first.direction(&seen.best.view), best, &place.zone));
    let more = if until > best { format!(" Visible until {}.", clock(until, &place.zone)) } else { String::new() };
    let (hint, words) = (way.unwrap_or_default(), format!("{words}.{more}"));
    SkyEvent { kind: Kind::Planets, title, icon: "🪐", is_big, from, until, best, moment: None, hint, words, shows }
}

/// People do not think in degrees. The moon is half of one wide, and a finger at the end of a stretched arm almost two.
fn gap(apart: f64) -> &'static str {
    match apart {
        ..0.3 => "Less than half a moon width apart",
        0.3..0.75 => "One moon width apart",
        0.75..1.25 => "Two moon widths apart",
        1.25..1.7 => "Three moon widths apart",
        1.7..2.6 => "About one finger apart at arm's length",
        2.6..4.2 => "About two fingers apart at arm's length",
        _ => "About three fingers apart at arm's length",
    }
}

/// The moon moves in front of a planet, which blinks out and comes back.
fn behind_the_moon(nights: &[Night], place: &Place) -> Vec<SkyEvent> {
    let mut found = vec![];
    for (night, planet) in nights.iter().flat_map(|night| Body::PLANETS.map(|planet| (night, planet))) {
        if !night.may_meet(Body::Moon, planet, 1.) {
            continue;
        }
        let near = night.steps.iter().filter(|step| {
            step.sun < needs(planet)
                && night.position(step, Body::Moon).at.apart(night.position(step, planet).at).to_degrees() < 0.6
        });
        let near: Vec<_> = near.collect();
        let (Some(first), Some(last)) = (near.first(), near.last()) else { continue };
        let from = first.at - SignedDuration::from_mins(10);
        let minutes = last.at.duration_since(from).as_mins() as i32 + 10;
        let covered = (0..=minutes).map(|minute| from + SignedDuration::from_mins(1) * minute).filter(|at| {
            let view = place.view(*at);
            let moon = view.position(Body::Moon);
            moon.at.apart(view.position(planet).at) < half_width(Body::Moon, moon.distance)
                && view.direction(moon.at).height > 3.
        });
        let covered: Vec<Timestamp> = covered.collect();
        let (Some(from), Some(until)) = (covered.first(), covered.last()) else { continue };
        let words = format!(
            "{} disappears behind the moon at {} and reappears at {}. Best with binoculars.",
            planet.name(),
            clock(*from, &place.zone),
            clock(*until, &place.zone),
        );
        found.push(SkyEvent {
            kind: Kind::Planets,
            title: format!("Moon covers {}", planet.name()),
            icon: "🪐",
            is_big: true,
            // To be there in time.
            from: *from - SignedDuration::from_mins(10),
            until: *until + SignedDuration::from_mins(10),
            best: *from - SignedDuration::from_mins(2),
            moment: None,
            hint: hint(place.view(*from).look_at(Body::Moon), *from, &place.zone),
            words,
            shows: vec![Target::Body(Body::Moon), Target::Body(planet)],
        });
    }
    found
}

/// Mars, Jupiter and Saturn when the earth is between them and the sun.
fn at_their_brightest(nights: &[Night], place: &Place) -> Vec<SkyEvent> {
    let mut found = vec![];
    for planet in [Body::Mars, Body::Jupiter, Body::Saturn] {
        let across = |night: &Night| {
            let moment = Moment::new(night.steps[night.steps.len() / 2].at);
            let away = moment.on_ecliptic(planet).0 - moment.on_ecliptic(Body::Sun).0;
            // Nothing when it is right across, and less each night.
            away.rem_euclid(TAU) - PI
        };
        for pair in nights.windows(2) {
            let (before, after) = (across(&pair[0]), across(&pair[1]));
            if !(before > 0. && after <= 0.) || before - after > 0.2 {
                continue;
            }
            let night = if before < -after { &pair[0] } else { &pair[1] };
            let seen = night
                .steps
                .iter()
                .filter(|step| step.sun < needs(planet))
                .map(|step| (step, night.direction(step, planet)));
            let seen: Vec<_> = seen.filter(|(_, direction)| direction.height > 5.).collect();
            let Some((highest, at)) = seen.iter().max_by(|a, b| a.1.height.total_cmp(&b.1.height)) else { continue };
            found.push(SkyEvent {
                kind: Kind::Planets,
                title: format!("{} at its brightest", planet.name()),
                icon: "🪐",
                is_big: false,
                from: seen[0].0.at,
                until: seen[seen.len() - 1].0.at,
                best: highest.at,
                moment: None,
                hint: hint(*at, highest.at, &place.zone),
                words: "At opposition: closest to the Earth, and visible all night.".into(),
                shows: vec![Target::Body(planet)],
            });
        }
    }
    found
}

/// Mercury and Venus are never far from the sun. This finds the evenings and mornings when they stand highest.
fn near_the_sun(from: Date, to: Date, place: &Place) -> Vec<SkyEvent> {
    let mut found = vec![];
    for (planet, around, dark, least) in [(Body::Mercury, 12, -7., 6.), (Body::Venus, 45, -4., 10.)] {
        for evening in [true, false] {
            let day = |away: i32| from.saturating_add(away.days());
            let many = (to - from).get_days() + 2 * around;
            let good: Vec<f64> =
                (0..=many).map(|away| height_at_dusk(day(away - around), planet, dark, evening, place)).collect();
            for index in around as usize..=(many - around) as usize {
                let near = &good[index - around as usize..=index + around as usize];
                let is_best = near.iter().enumerate().all(|(other, height)| {
                    *height < good[index] || (*height == good[index] && other >= around as usize)
                });
                if good[index] < least || !is_best {
                    continue;
                }
                let day = day(index as i32 - around);
                // The night that ends with this morning began the day before.
                let night = Night::of(if evening { day } else { day.saturating_sub(1.day()) }, place);
                let middle = night.steps.len() / 2;
                let half = if evening { &night.steps[..middle] } else { &night.steps[middle..] };
                let seen =
                    half.iter().filter(|step| step.sun < needs(planet) && night.direction(step, planet).height > 3.);
                let seen: Vec<_> = seen.collect();
                let Some(best) = (if evening { seen.first() } else { seen.last() }) else { continue };
                let words =
                    if evening { "In the evening sky, after sunset." } else { "In the morning sky, before sunrise." };
                found.push(SkyEvent {
                    kind: Kind::Planets,
                    title: format!("Best time to see {}", planet.name()),
                    icon: "🪐",
                    is_big: false,
                    from: seen[0].at,
                    until: seen[seen.len() - 1].at,
                    best: best.at,
                    moment: None,
                    hint: hint(night.direction(best, planet), best.at, &place.zone),
                    words: words.into(),
                    shows: vec![Target::Body(planet)],
                });
            }
        }
    }
    found
}

/// How high a planet stands when the sun is so far down, as a measure of how easy it is to see.
fn height_at_dusk(day: Date, planet: Body, dark: f64, evening: bool, place: &Place) -> f64 {
    let at = noon(day, place) + SignedDuration::from_hours(if evening { 6 } else { -6 });
    let moment = Moment::new(at);
    let (sun, planet) = (moment.position(Body::Sun), moment.position(planet));
    let latitude = place.latitude.clamp(-89.9, 89.9).to_radians();
    let up = |declination: f64, turn: f64| {
        latitude.sin() * declination.sin() + latitude.cos() * declination.cos() * turn.cos()
    };
    let turn = (dark.to_radians().sin() - latitude.sin() * sun.at.declination.sin())
        / (latitude.cos() * sun.at.declination.cos());
    if turn.abs() > 1. {
        return -90.;
    }
    let turn = if evening { turn.acos() } else { -turn.acos() };
    let height = up(planet.at.declination, turn + sun.at.ascension - planet.at.ascension).asin().to_degrees();
    // A thin crescent is faint. Mercury is much harder to see then.
    let apart = sun.at.apart(planet.at);
    let to_sun =
        (sun.distance.powi(2) + planet.distance.powi(2) - 2. * sun.distance * planet.distance * apart.cos()).sqrt();
    let phase = ((to_sun.powi(2) + planet.distance.powi(2) - sun.distance.powi(2)) / (2. * to_sun * planet.distance))
        .clamp(-1., 1.);
    let lit = (1. + phase) / 2.;
    height - (0.5 - lit).max(0.) * 12.
}
