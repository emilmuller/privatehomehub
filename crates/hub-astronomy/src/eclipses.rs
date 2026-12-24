use std::f64::consts::PI;

use hub_dates::moon_phases;
use hub_protocol::calendar::MoonPhase;
use jiff::{SignedDuration, Timestamp, civil::Date};

use crate::{
    Body, EARTH_RADIUS, Kind, Moment, Place, SkyEvent, Target, half_width,
    words::{clock, hint},
};

const MINUTE: SignedDuration = SignedDuration::from_mins(1);
/// The air bends the light, so that the sun and the moon show a little before they are up.
const HORIZON: f64 = -0.6;

pub fn between(from: Date, to: Date, place: &Place) -> Vec<SkyEvent> {
    let phases = |phase| {
        let years = from.year()..=to.year();
        let mut all: Vec<_> = years.flat_map(|year| moon_phases(year, phase)).collect();
        all.sort_unstable();
        all.dedup();
        // On whole minutes, because people read them.
        let all = all.into_iter().map(|at| at - SignedDuration::from_secs(at.as_second().rem_euclid(60)));
        all.filter(|at| (from..to).contains(&place.day(*at)))
    };
    let of_the_moon = phases(MoonPhase::Full).filter_map(|full| of_the_moon(full, place));
    of_the_moon.chain(phases(MoonPhase::New).filter_map(|new| of_the_sun(new, place))).collect()
}

/// The moon in the shadow of the earth.
struct Shadow {
    apart: f64,
    shadow: f64,
    moon: f64,
}

impl Shadow {
    fn at(at: Timestamp) -> Self {
        let moment = Moment::new(at);
        let (sun, moon) = (moment.position(Body::Sun), moment.position(Body::Moon));
        let wide = |distance: f64| (EARTH_RADIUS / distance).asin();
        // The air makes the shadow a little bigger than the earth alone would.
        let shadow = 1.01 * wide(moon.distance) + wide(sun.distance) - half_width(Body::Sun, sun.distance);
        Self { apart: moon.at.apart(sun.at.opposite()), shadow, moon: half_width(Body::Moon, moon.distance) }
    }

    /// How much of the moon is covered, from 0 to 1.
    fn covered(&self) -> f64 {
        covered(self.apart, self.moon, self.shadow)
    }
}

/// The most of it that is covered while it can be seen.
fn percent(covered: impl Iterator<Item = f64>) -> String {
    format!("{}%", (covered.fold(0., f64::max) * 100.).round().clamp(1., 99.))
}

/// A little less of an eclipse is better than one behind the house of the neighbors.
fn clear(height: f64) -> f64 {
    0.5 + 0.5 * (height / 5.).clamp(0., 1.)
}

fn of_the_moon(full: Timestamp, place: &Place) -> Option<SkyEvent> {
    if Shadow::at(full).apart.to_degrees() > 1.6 {
        return None;
    }
    let steps: Vec<_> = (-180..=180).map(|minute| full + MINUTE * minute).collect();
    let steps: Vec<_> = steps
        .into_iter()
        .map(|at| (at, Shadow::at(at).covered(), place.view(at).look_at(Body::Moon)))
        .filter(|(_, covered, _)| *covered > 0.)
        .collect();
    let most_anywhere = steps.iter().map(|(_, covered, _)| *covered).fold(0., f64::max);
    let seen: Vec<_> = steps.into_iter().filter(|(.., direction)| direction.height > HORIZON).collect();
    let (best, covered, direction) =
        *seen.iter().max_by(|a, b| (a.1 * clear(a.2.height)).total_cmp(&(b.1 * clear(b.2.height))))?;
    // A few minutes at the horizon are nothing to get up for.
    if seen.len() < 10 || covered < 0.02 {
        return None;
    }
    let total: Vec<_> = seen.iter().filter(|(_, covered, _)| *covered >= 1.).map(|(at, ..)| *at).collect();
    let time = |at| clock(at, &place.zone);
    let (title, first) = match (total.first(), total.last()) {
        (Some(first), Some(last)) => (
            "Total lunar eclipse",
            format!("Total from {} to {}, when the moon turns dark red.", time(*first), time(*last)),
        ),
        _ => {
            let title = if most_anywhere >= 1. { "Lunar eclipse" } else { "Partial lunar eclipse" };
            (title, format!("The Earth's shadow covers {} of the moon.", percent(seen.iter().map(|seen| seen.1))))
        }
    };
    let (from, until) = (seen.first()?.0, seen.last()?.0);
    let more = if seen.first()?.2.height < 1.5 {
        " The moon rises already eclipsed."
    } else if seen.last()?.2.height < 1.5 {
        " The moon sets before it ends."
    } else {
        ""
    };
    // The middle of the time when it is all red.
    let best = if total.is_empty() { best } else { total[total.len() / 2] };
    Some(SkyEvent {
        kind: Kind::Eclipse,
        title: title.into(),
        icon: "🌘",
        is_big: true,
        from,
        until,
        best,
        moment: None,
        hint: hint(direction, best, &place.zone),
        words: first + more,
        shows: vec![Target::Body(Body::Moon)],
    })
}

/// How much of something round is covered by something else, from 0 to 1. Given are how far their middles are from each
/// other, and how wide each is.
fn covered(apart: f64, behind: f64, front: f64) -> f64 {
    if apart >= behind + front {
        return 0.;
    }
    if apart <= (behind - front).abs() {
        return (front / behind).powi(2).min(1.);
    }
    let part = |a: f64, b: f64| {
        let angle = ((apart * apart + a * a - b * b) / (2. * apart * a)).clamp(-1., 1.).acos();
        a * a * (angle - angle.sin() * angle.cos())
    };
    (part(behind, front) + part(front, behind)) / (PI * behind * behind)
}

fn of_the_sun(new: Timestamp, place: &Place) -> Option<SkyEvent> {
    let moment = Moment::new(new);
    if moment.position(Body::Sun).at.apart(moment.position(Body::Moon).at).to_degrees() > 1.6 {
        return None;
    }
    struct Seen {
        at: Timestamp,
        covered: f64,
        height: f64,
        is_inside: bool,
        is_total: bool,
    }
    let seen = (-240..=240).filter_map(|minute| {
        let at = new + MINUTE * minute;
        let view = place.view(at);
        let (sun, moon) = (view.position(Body::Sun), view.position(Body::Moon));
        let height = view.direction(sun.at).height;
        let apart = sun.at.apart(moon.at);
        let (wide_sun, wide_moon) = (half_width(Body::Sun, sun.distance), half_width(Body::Moon, moon.distance));
        let covered = covered(apart, wide_sun, wide_moon);
        let is_inside = apart < (wide_sun - wide_moon).abs();
        (covered > 0. && height > HORIZON).then_some(Seen {
            at,
            covered,
            height,
            is_inside,
            is_total: is_inside && wide_moon > wide_sun,
        })
    });
    let seen: Vec<_> = seen.collect();
    let worth = |seen: &Seen| seen.covered * clear(seen.height);
    let best = seen.iter().max_by(|a, b| worth(a).total_cmp(&worth(b)))?;
    if best.covered < 0.01 {
        return None;
    }
    let whole: Vec<_> = seen.iter().filter(|seen| seen.is_inside).collect();
    let mut careful = "Use eclipse glasses.";
    let (title, words) = match (whole.first(), whole.last()) {
        (Some(first), Some(last)) if first.is_total => {
            // It is counted in whole minutes here, and can begin and end between two of them.
            let minutes = (last.at.duration_since(first.at).as_mins() + 1).max(1);
            let long = if minutes == 1 { "about a minute".into() } else { format!("about {minutes} minutes") };
            careful = "Use eclipse glasses before and after totality.";
            ("Total solar eclipse", format!("Totality lasts {long}."))
        }
        (Some(_), Some(_)) => ("Annular solar eclipse", "The moon covers all but a ring of the sun.".into()),
        _ => {
            let most = percent(seen.iter().map(|seen| seen.covered));
            ("Partial solar eclipse", format!("The moon covers {most} of the sun."))
        }
    };
    let (first, last) = (seen.first()?, seen.last()?);
    let more = if first.height < 1. {
        " The sun rises already eclipsed."
    } else if last.height < 1. {
        " The sun sets before it ends."
    } else {
        ""
    };
    Some(SkyEvent {
        kind: Kind::Eclipse,
        title: title.into(),
        icon: "🕶️",
        is_big: true,
        from: first.at,
        until: last.at,
        best: best.at,
        moment: None,
        hint: hint(place.view(best.at).look_at(Body::Sun), best.at, &place.zone),
        words: format!("{words}{more} {careful}"),
        shows: vec![Target::Body(Body::Sun)],
    })
}
