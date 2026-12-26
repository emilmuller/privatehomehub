//! A night from noon to noon, in steps.

use std::f64::consts::TAU;

use jiff::{SignedDuration, Timestamp, civil::Date, tz::TimeZone};

use crate::{Body, Direction, Moment, Place, Point, Position, View};

pub const STEP: SignedDuration = SignedDuration::from_mins(10);
const STEPS: i32 = 24 * 6;

pub struct Night {
    pub steps: Vec<Step>,
    from: Slow,
    to: Slow,
}

pub struct Step {
    pub at: Timestamp,
    /// How far it is through the night, from 0 to 1.
    part: f64,
    pub view: View,
    /// How far the sun stands over the horizon, in degrees.
    pub sun: f64,
}

/// Everything that moves so little in a day that two looks at it are enough.
struct Slow([Position; 6]);

const SLOW: [Body; 6] = [Body::Sun, Body::Mercury, Body::Venus, Body::Mars, Body::Jupiter, Body::Saturn];

impl Slow {
    fn at(moment: &Moment) -> Self {
        Self(SLOW.map(|body| moment.position(body)))
    }
}

impl Night {
    /// The day is that of the evening. The morning belongs to the one after it.
    pub fn of(day: Date, place: &Place) -> Self {
        // On round times, because people read them.
        let round = STEP.as_secs();
        let noon = noon(day, place).as_second().div_euclid(round) * round;
        let noon = Timestamp::from_second(noon).unwrap_or(Timestamp::UNIX_EPOCH);
        let end = noon + STEP * STEPS;
        let (from, to) = (Slow::at(&Moment::new(noon)), Slow::at(&Moment::new(end)));
        let mut night = Self { steps: vec![], from, to };
        let steps = (0..=STEPS).map(|step| {
            let at = noon + STEP * step;
            let (view, part) = (place.view(at), f64::from(step) / f64::from(STEPS));
            let sun = view.direction(night.slow(Body::Sun, part).at).height;
            Step { at, part, view, sun }
        });
        let steps = steps.collect();
        night.steps = steps;
        night
    }

    fn slow(&self, body: Body, part: f64) -> Position {
        let index = SLOW.iter().position(|slow| *slow == body).unwrap_or(0);
        let (a, b) = (self.from.0[index], self.to.0[index]);
        let turn = (b.at.ascension - a.at.ascension + TAU / 2.).rem_euclid(TAU) - TAU / 2.;
        let declination = a.at.declination + (b.at.declination - a.at.declination) * part;
        Position {
            at: Point { ascension: (a.at.ascension + turn * part).rem_euclid(TAU), declination },
            distance: a.distance + (b.distance - a.distance) * part,
        }
    }

    /// If two come within so many degrees of each other in this night. It can be wrong, but only by saying yes.
    pub fn may_meet(&self, a: Body, b: Body, limit: f64) -> bool {
        let middle = &self.steps[self.steps.len() / 2];
        let moves = if a == Body::Moon || b == Body::Moon { 9. } else { 2. };
        self.position(middle, a).at.apart(self.position(middle, b).at).to_degrees() < limit + moves
    }

    /// As somebody here sees it.
    pub fn position(&self, step: &Step, body: Body) -> Position {
        match body {
            Body::Moon => step.view.position(Body::Moon),
            other => step.view.from_here(self.slow(other, step.part)),
        }
    }

    pub fn direction(&self, step: &Step, body: Body) -> Direction {
        step.view.direction(self.position(step, body).at)
    }
}

/// When the sun stands highest, more or less. Clocks can be hours away from it.
pub fn noon(day: Date, place: &Place) -> Timestamp {
    // On whole minutes, because people read them.
    let utc = TimeZone::UTC.to_timestamp(day.at(12, 0, 0, 0)).unwrap_or(Timestamp::UNIX_EPOCH);
    let noon = utc - SignedDuration::from_mins((place.longitude * 4.) as i64);
    // On the other side of the date line that is the noon of another day.
    let off = (place.day(noon) - day).get_days();
    noon - SignedDuration::from_hours(24) * off
}
