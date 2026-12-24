use jiff::{
    SignedDuration, Timestamp, ToSpan,
    civil::{Date, date},
    tz::TimeZone,
};

use crate::{
    Body, Kind, Moment, Place, Point, SkyEvent, Target, compass, moon_light,
    night::{Night, Step},
    words::clock,
};

struct Shower {
    name: &'static str,
    /// When it is strongest: how far the sun is on its way through the year, in degrees of the year 2000.
    peak: f64,
    radiant: Point,
    /// How many somebody would see in an hour under a perfect sky with the radiant straight above.
    rate: f64,
    /// How many more there are of each fainter step of brightness.
    faint: f64,
    /// How quickly it gets stronger and weaker around the peak.
    slope: f64,
}

const fn shower(name: &'static str, peak: f64, radiant: (f64, f64), rate: f64, faint: f64, slope: f64) -> Shower {
    Shower { name, peak, radiant: Point::new(radiant.0, radiant.1), rate, faint, slope }
}

/// The ones that people without experience see, from the calendar for 2027 of the International Meteor Organization. The
/// slopes are those of Peter Jenniskens, 1994.
const SHOWERS: [Shower; 9] = [
    shower("Quadrantid", 283.15, (230., 49.), 80., 2.1, 2.5),
    shower("Lyrid", 32.32, (271., 34.), 18., 2.1, 0.22),
    shower("Eta Aquariid", 45.5, (338., -1.), 50., 2.4, 0.08),
    shower("Southern Delta Aquariid", 128., (340., -16.), 25., 2.5, 0.091),
    shower("Perseid", 140., (48., 58.), 110., 2.2, 0.2),
    shower("Orionid", 208., (95., 16.), 20., 2.5, 0.12),
    shower("Leonid", 235.27, (152., 22.), 15., 2.5, 0.39),
    shower("Geminid", 262.2, (112., 33.), 150., 2.6, 0.39),
    shower("Ursid", 270.7, (217., 76.), 10., 2.8, 0.61),
];

/// The faintest stars that people see far from towns.
const DARK: f64 = 6.2;
/// How many steps of brightness a full moon takes away.
const BRIGHT: f64 = 1.8;
/// With fewer in an hour, people go back in before they have seen one.
const WORTH_IT: f64 = 8.;
/// With as many as this, people stay up for them.
const BIG: f64 = 20.;

pub fn between(from: Date, to: Date, place: &Place) -> Vec<SkyEvent> {
    let years = from.year()..=to.year();
    let found = years.flat_map(|year| SHOWERS.iter().filter_map(move |shower| Some((shower, peak(shower, year)?))));
    let near = found.filter(|(_, peak)| {
        let day = place.day(*peak);
        day >= from.saturating_sub(3.days()) && day <= to.saturating_add(3.days())
    });
    near.filter_map(|(shower, peak)| best_night(shower, peak, place)).collect()
}

fn peak(shower: &Shower, year: i16) -> Option<Timestamp> {
    let start = TimeZone::UTC.to_timestamp(date(year, 1, 1).at(0, 0, 0, 0)).ok()?;
    // On the first of January the sun is at about 280 degrees, and it needs a year for all 360.
    let mut found = start + days((shower.peak - 280.2).rem_euclid(360.) / 360. * 365.2422);
    for _ in 0..4 {
        let missing = (shower.peak - Moment::new(found).solar_longitude() + 180.).rem_euclid(360.) - 180.;
        found += days(missing / 360. * 365.2422);
    }
    Some(found)
}

fn days(days: f64) -> SignedDuration {
    SignedDuration::from_secs((days * 86_400.) as i64)
}

/// How many somebody can expect to see in an hour, and how much of the sky the moon spoils.
fn rate(shower: &Shower, peak: Timestamp, night: &Night, step: &Step, moon_light: f64) -> (f64, f64) {
    let height = step.view.direction(step.view.moment.precessed(shower.radiant)).height;
    if height <= 0. || step.sun > -9. {
        return (0., 0.);
    }
    let away = step.at.duration_since(peak).as_secs_f64().abs() / 86_400.;
    let strength = shower.rate * 10_f64.powf(-shower.slope * away);
    let dusk = ((step.sun + 18.) / 9. * 2.5).max(0.);
    let moon = night.direction(step, Body::Moon).height;
    let moon =
        if moon > 0. { BRIGHT * moon_light.powf(1.2) * (0.3 + 2. * moon.to_radians().sin()).min(1.) } else { 0. };
    let faintest = DARK - dusk - moon;
    (strength * height.to_radians().sin() * shower.faint.powf(faintest - 6.5), moon)
}

fn best_night(shower: &Shower, peak: Timestamp, place: &Place) -> Option<SkyEvent> {
    let day = place.day(peak);
    let nights = (-2..=1).map(|away| Night::of(day.saturating_add(away.days()), place));
    let nights = nights.map(|night| {
        let light = moon_light(&night.steps[night.steps.len() / 2].view.moment);
        let rates: Vec<_> = night.steps.iter().map(|step| rate(shower, peak, &night, step, light)).collect();
        (night, rates)
    });
    let most = |rates: &[(f64, f64)]| rates.iter().map(|(rate, _)| *rate).fold(0., f64::max);
    let (night, rates) = nights.max_by(|a, b| most(&a.1).total_cmp(&most(&b.1)))?;
    let most = most(&rates);
    if most < WORTH_IT {
        return None;
    }
    let best = rates.iter().position(|(rate, _)| *rate == most)?;
    let is_good = |index: &usize| rates[*index].0 > most * 0.45;
    let first = (0..=best).rev().take_while(is_good).last()?;
    let last = (best..rates.len()).take_while(is_good).last()?;
    let at = |index: usize| night.steps[index].at;
    let moon = |index: usize| rates[index].1 > 0.6;
    let round = if most >= 30. { (most / 10.).round() * 10. } else { (most / 5.).round().max(1.) * 5. };
    let time = |index: usize| clock(at(index), &place.zone);
    let mut words =
        format!("Up to {round} meteors an hour under a dark sky. Visible {} to {}.", time(first), time(last));
    words += &match (moon(first), moon(last), moon(best)) {
        (true, true, true) => " Moonlight hides the faint ones.".to_owned(),
        (true, false, _) => {
            let gone = (first..=last).find(|index| !moon(*index)).unwrap_or(last);
            format!(" Best after {}, when the moon has set.", clock(at(gone), &place.zone))
        }
        (false, true, _) => {
            let up = (first..=last).find(|index| moon(*index)).unwrap_or(last);
            format!(" The moon rises around {}.", clock(at(up), &place.zone))
        }
        _ => String::new(),
    };
    let radiant = night.steps[best].view.moment.precessed(shower.radiant);
    let way = night.steps[best].view.direction(radiant);
    words += &match way.height {
        65.0.. => " They appear to come from straight above.".to_owned(),
        _ => format!(" They appear to come from the {}.", compass(way.azimuth)),
    };
    Some(SkyEvent {
        kind: Kind::Meteors,
        title: format!("{} meteor shower", shower.name),
        icon: "🌠",
        is_big: most >= BIG,
        from: at(first),
        until: at(last),
        best: at(best),
        moment: None,
        hint: format!("Peak around {}", clock(at(best), &place.zone)),
        words,
        shows: vec![Target::Radiant(radiant)],
    })
}
