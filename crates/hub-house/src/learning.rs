//! How fast each room gets warmer and colder, from its history. The rooms use it to begin in time, see `early.ts` in
//! `packages/home`.
//!
//! Nothing of this is saved: each time it is worked out again from what was recorded. So a new heater, a stronger heat pump
//! or a room with new windows needs nobody to say so, because the latest times count most.

use serde::Serialize;

/// The history is looked at in pieces of this many minutes.
pub(crate) const STEP: usize = 5;
/// So far back.
pub(crate) const DAYS: usize = 60;

const STEPS_IN_HOUR: usize = 60 / STEP;
/// What everything begins with: a careful assumption, so that a room is rather too early than too late. In °C per hour, and
/// per hour and degree of difference to outside.
const GAIN: f64 = 1.0;
const LOSS: f64 = 0.03;
/// Everything that is colder or warmer than that by itself is a mistake or an open window.
const LOSSES: std::ops::RangeInclusive<f64> = 0.005..=0.3;
/// About so many times count, the latest most. With more of them it gets a bit more exact in a home where nothing changes,
/// and takes much longer to notice another heater.
const LATEST: f64 = 4.0;
/// A bit slower than usual, because too late is worse than too early. 0.5 would be right in the middle.
const SLOWER: f64 = 0.35;
/// How much the quiet nights say about what a room loses, compared to warmer and colder mornings.
const QUIET: f64 = 30.0;
/// How much the assumption counts.
const ASSUMED: f64 = 0.3;

/// How a room was in a few minutes.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Step {
    pub inside: Option<f64>,
    pub outside: Option<f64>,
    /// What everything in the room is working towards.
    pub target: Option<f64>,
    /// The share of the time in which something heated.
    pub heats: f64,
    pub cools: f64,
    /// Otherwise the sun may heat the room.
    pub is_night: bool,
}

/// How fast a room gets warmer or colder while everything in it that can works as much as it can.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub(crate) struct Speed {
    /// °C in an hour, if it's as warm outside as inside.
    pub gain: f64,
    /// °C in an hour that are lost for each degree of difference to outside.
    pub loss: f64,
}

/// `Learned` in `early.ts`.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub(crate) struct Learned {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heat: Option<Speed>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cool: Option<Speed>,
    /// How warm it will be outside in the next hours.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outside: Option<f64>,
}

impl Learned {
    /// From the steps, the oldest first. `outside` is how warm it will be in the next hours, if anybody knows.
    pub fn of(steps: &[Step], outside: Option<f64>) -> Self {
        // Without the weather, what a room loses is a part of how fast it gets warm.
        let loss = outside.map(|_| loss(steps));
        let speed = |sign| speed(steps, sign, loss.unwrap_or(0.0));
        let learned = Self { heat: speed(1.0), cool: speed(-1.0), outside };
        if learned.heat.is_none() && learned.cool.is_none() { Self::default() } else { learned }
    }
}

/// How much a room loses in an hour for each degree of difference to outside: how it cools down in nights without heating.
fn loss(steps: &[Step]) -> f64 {
    // As if there were four hours that say the usual, with 15° of difference.
    let usual = 15.0 * 15.0 * 4.0;
    let (mut above, mut below) = (LOSS * usual, usual);
    let is_quiet = |step: &Step| step.is_night && step.heats == 0.0 && step.cools == 0.0;
    for quiet in steps.chunk_by(|one, next| is_quiet(one) && is_quiet(next)).filter(|all| is_quiet(&all[0])) {
        // In the beginning the heaters are still warm.
        let Some(quiet) = quiet.get(STEPS_IN_HOUR / 2..).filter(|quiet| quiet.len() > STEPS_IN_HOUR) else { continue };
        let Some(Stretch { hours, slope, difference }) = Stretch::of(quiet) else { continue };
        if difference.abs() >= 5.0 {
            above -= slope * difference * hours;
            below += difference * difference * hours;
        }
    }
    (above / below).clamp(*LOSSES.start(), *LOSSES.end())
}

/// What everything that heats does, or with -1 what cools. None if that never happened.
fn speed(steps: &[Step], sign: f64, loss: f64) -> Option<Speed> {
    let share = |step: &Step| if sign > 0.0 { step.heats } else { step.cools };
    let missing = |step: &Step| Some((step.target? - step.inside?) * sign);
    // While a room is as it should be, a heat pump works only as much as it has to.
    let is_busy = |step: &Step| share(step) > 0.9 && missing(step).is_some_and(|missing| missing > 0.4);
    // By how much, at which difference to outside, and how much that says.
    let mut times: Vec<(f64, f64, f64)> = Vec::new();
    let mut left = LATEST;
    for busy in steps.chunk_by(|one, next| is_busy(one) && is_busy(next)).rev().filter(|all| is_busy(&all[0])) {
        let Some(Stretch { hours, slope, difference }) = Stretch::of(busy).filter(|all| all.hours >= 0.25) else {
            continue;
        };
        // A short time says little, and the latest ones say most.
        let weight = (missing(&busy[0])? * 0.5).min(1.0) * hours.min(1.0) * (left / LATEST);
        left -= weight;
        times.push((slope * sign, difference * sign, weight));
        if left < 0.05 {
            break;
        }
    }
    let all: f64 = times.iter().map(|(.., weight)| weight).sum();
    if all <= 0.0 {
        return None;
    }
    // On colder days it takes longer, which shows better what a room loses while it's heated than how it cools down.
    let mean = |of: fn(&(f64, f64, f64)) -> f64| times.iter().map(|one| of(one) * one.2).sum::<f64>() / all;
    let (slope, difference) = (mean(|one| one.0), mean(|one| one.1));
    let (mut above, mut below) = (loss * QUIET, QUIET);
    for (one_slope, one_difference, weight) in &times {
        above -= (one_slope - slope) * (one_difference - difference) * weight;
        below += (one_difference - difference).powi(2) * weight;
    }
    let loss = if loss > 0.0 { (above / below).clamp(*LOSSES.start(), *LOSSES.end()) } else { 0.0 };
    let mut gains: Vec<(f64, f64)> =
        times.iter().map(|(slope, difference, weight)| (slope + loss * difference, *weight)).collect();
    // In this weather. Otherwise a room that is thought to be slow begins right in the evening, never cools down, and so
    // never shows that it's faster.
    gains.push((GAIN + loss * difference, ASSUMED));
    gains.sort_by(|(one, _), (other, _)| one.total_cmp(other));
    let mut before = 0.0;
    let (gain, _) = gains.iter().find(|(_, weight)| {
        before += weight;
        before >= (all + ASSUMED) * SLOWER
    })?;
    Some(Speed { gain: gain.max(0.0), loss })
}

/// How a room changed over some time.
struct Stretch {
    hours: f64,
    /// In °C per hour.
    slope: f64,
    /// How much warmer it was inside than outside, and 0 if nobody knows.
    difference: f64,
}

impl Stretch {
    fn of(steps: &[Step]) -> Option<Self> {
        let hours = (steps.len().checked_sub(1)?) as f64 / STEPS_IN_HOUR as f64;
        let (first, last) = (steps.first()?.inside?, steps.last()?.inside?);
        let known = steps.iter().filter_map(|step| Some(step.inside? - step.outside?));
        let (sum, count) = known.fold((0.0, 0), |(sum, count), one| (sum + one, count + 1));
        let difference = if count > 0 { sum / f64::from(count) } else { 0.0 };
        (hours > 0.0).then(|| Self { hours, slope: (last - first) / hours, difference })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A room with walls and furniture that get warm much slower than the air.
    #[derive(Clone)]
    struct House {
        air: f64,
        walls: f64,
        /// In kWh for one degree.
        air_holds: f64,
        walls_hold: f64,
        /// In kW for one degree of difference.
        air_to_walls: f64,
        air_to_outside: f64,
        walls_to_outside: f64,
        /// In kW.
        heater: f64,
        /// Every second evening, for three hours.
        stove: f64,
        /// At noon.
        sun: f64,
        /// How warm it is outside on average.
        outside: f64,
        /// What the sensor can tell apart.
        sensor: f64,
    }

    const LIGHT: House = House {
        air: 18.0,
        walls: 17.0,
        air_holds: 0.2,
        walls_hold: 1.2,
        air_to_walls: 0.25,
        air_to_outside: 0.03,
        walls_to_outside: 0.02,
        heater: 2.0,
        stove: 0.0,
        sun: 0.6,
        outside: -2.0,
        sensor: 0.1,
    };
    const HEAVY: House = House {
        air_holds: 0.5,
        walls_hold: 7.0,
        air_to_walls: 0.8,
        air_to_outside: 0.07,
        walls_to_outside: 0.05,
        heater: 5.5,
        sun: 1.5,
        ..LIGHT
    };

    /// Always the same accidents.
    struct Chance(u64);
    impl Chance {
        fn next(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) as f64 / f64::from(u32::MAX >> 1)
        }
    }

    /// The same as `hours` in `early.ts`.
    fn hours(from: f64, to: f64, learned: &Learned) -> f64 {
        let Speed { gain, loss } = learned.heat.unwrap_or(Speed { gain: GAIN, loss: 0.0 });
        let missing = (to - from).max(0.0);
        let Some(outside) = learned.outside.filter(|_| loss > 0.0) else { return missing / gain };
        let most = outside + gain / loss;
        if most <= to || missing == 0.0 {
            return if missing > 0.0 { f64::INFINITY } else { 0.0 };
        }
        ((most - from) / (most - to)).ln() / loss
    }

    struct Life {
        house: House,
        steps: Vec<Step>,
        chance: Chance,
        /// The change of the weather from day to day.
        front: f64,
        is_on: bool,
        knows_weather: bool,
    }

    const DAY: usize = 24 * STEPS_IN_HOUR;
    const MORNING: usize = 13 * STEPS_IN_HOUR / 2;
    const WARM: f64 = 21.0;
    const COLD: f64 = 18.0;

    impl Life {
        fn new(house: House) -> Self {
            Self { house, steps: Vec::new(), chance: Chance(7), front: 0.0, is_on: false, knows_weather: true }
        }

        fn outside_at(&self, minute: usize) -> f64 {
            let hour = minute as f64 / 60.0;
            self.house.outside + self.front + 3.0 * ((hour - 15.0) / 24.0 * std::f64::consts::TAU).cos()
        }

        /// Lives a day from noon to noon. Returns by how many minutes the room was warm too late in the morning.
        fn day(&mut self) -> i64 {
            self.front = self.front * 0.7 + (self.chance.next() - 0.5) * 8.0;
            let has_fire = self.chance.next() < 0.5;
            let clouds = self.chance.next();
            let mut has_begun = false;
            let mut warm_at = None;
            let mut learned = Learned::default();
            for step in 0..DAY {
                let now = (step + DAY / 2) % DAY;
                let hour = now as f64 / STEPS_IN_HOUR as f64;
                let outside = self.outside_at(now * STEP);
                let seen = (self.house.air / self.house.sensor).round() * self.house.sensor;
                if step % STEPS_IN_HOUR == 0 {
                    let recent = self.steps.len().saturating_sub(DAYS * DAY);
                    let soon = (0..6).map(|hour| self.outside_at((now * STEP + hour * 60) % 1440)).sum::<f64>() / 6.0;
                    learned = Learned::of(&self.steps[recent..], self.knows_weather.then_some(soon));
                }
                let is_day = (6.5..22.5).contains(&hour);
                if !is_day && step > DAY / 2 - 2 * STEPS_IN_HOUR && !has_begun {
                    let left = (if now > MORNING { MORNING + DAY - now } else { MORNING - now }) as f64;
                    has_begun = hours(seen, WARM, &learned).min(12.0) * STEPS_IN_HOUR as f64 >= left;
                }
                let target = if is_day || has_begun { WARM } else { COLD };
                self.is_on = target - seen > 0.3 || (self.is_on && target - seen > -0.3);
                if has_begun && warm_at.is_none() && seen >= WARM - 0.3 {
                    warm_at = Some(step);
                }
                self.steps.push(Step {
                    inside: Some(seen),
                    outside: self.knows_weather.then_some(outside),
                    target: Some(target),
                    heats: f64::from(u8::from(self.is_on)),
                    cools: 0.0,
                    is_night: !(7.0..22.0).contains(&hour),
                });
                let fire = if has_fire && (17.0..20.0).contains(&hour) { self.house.stove } else { 0.0 };
                let sun = ((hour - 12.0).abs() < 4.0)
                    .then(|| self.house.sun * clouds * (1.0 - (hour - 12.0).abs() / 4.0))
                    .unwrap_or_default();
                let heat = fire + sun + if self.is_on { self.house.heater } else { 0.0 };
                self.live(heat, outside);
            }
            let should = DAY / 2 + MORNING;
            (warm_at.unwrap_or(DAY) as i64 - should as i64) * STEP as i64
        }

        fn live(&mut self, heat: f64, outside: f64) {
            let House { air_holds, walls_hold, air_to_walls, air_to_outside, walls_to_outside, .. } = self.house;
            // A minute at a time, because the air changes fast.
            for _ in 0..STEP {
                let (air, walls) = (self.house.air, self.house.walls);
                let to_walls = (air - walls) * air_to_walls;
                self.house.air += (heat - to_walls - (air - outside) * air_to_outside) / air_holds / 60.0;
                self.house.walls += (to_walls - (walls - outside) * walls_to_outside) / walls_hold / 60.0;
            }
        }
    }

    /// How many minutes each of the days was off. The first ones are for learning.
    fn days(life: &mut Life, count: usize) -> Vec<i64> {
        (0..count).map(|_| life.day()).collect()
    }

    fn are_mostly_within(minutes: i64, days: &[i64]) -> bool {
        days.iter().filter(|off| off.abs() <= minutes).count() * 10 >= days.len() * 8
    }

    #[test]
    fn rooms_are_warm_in_time() {
        let houses = [
            ("light", LIGHT),
            ("heavy", HEAVY),
            ("with a stove that nobody knows about", House { stove: 3.0, ..HEAVY }),
            ("cold", House { outside: -15.0, heater: 2.6, ..LIGHT }),
            ("with a rough sensor", House { sensor: 0.5, ..HEAVY }),
        ];
        for (name, house) in houses {
            let mut life = Life::new(house.clone());
            let all = days(&mut life, 30);
            assert!(are_mostly_within(20, &all[3..]), "{name}: {all:?}");
            assert!(all[3..].iter().all(|off| (-60..=45).contains(off)), "{name}: {all:?}");
            // Without the weather it's less exact.
            let mut life = Life { knows_weather: false, ..Life::new(house) };
            let all = days(&mut life, 30);
            assert!(are_mostly_within(40, &all[3..]), "{name}, without the weather: {all:?}");
        }
    }

    #[test]
    fn another_heater_is_known_after_a_few_days() {
        for factor in [0.8, 1.6] {
            let mut life = Life::new(HEAVY);
            days(&mut life, 20);
            life.house.heater *= factor;
            let all = days(&mut life, 20);
            assert!(are_mostly_within(30, &all[5..]), "{factor}: {all:?}");
        }
    }

    #[test]
    fn a_room_that_does_not_get_warm_enough_is_known() {
        let mut life = Life::new(House { heater: 1.25, outside: -8.0, ..LIGHT });
        days(&mut life, 15);
        let learned = Learned::of(&life.steps, Some(-12.0));
        assert!(hours(18.0, WARM, &learned) > 12.0, "{learned:?}");
        // In milder weather it does.
        let learned = Learned { outside: Some(12.0), ..learned };
        assert!(hours(18.0, WARM, &learned) < 6.0, "{learned:?}");
    }

    #[test]
    fn cooling_works_the_same_way() {
        let begin = Step { target: Some(23.0), cools: 1.0, outside: Some(27.0), ..Step::default() };
        // 2° in an hour, twice, and a break with the temperature that it should have.
        let cooling = (0..=12).map(|step| Step { inside: Some(26.0 - f64::from(step) / 6.0), ..begin });
        let pause = vec![Step { inside: Some(23.0), cools: 0.0, ..begin }; 12];
        let steps: Vec<Step> = cooling.clone().chain(pause).chain(cooling).collect();
        let learned = Learned::of(&steps, None);
        assert_eq!((learned.heat, learned.cool), (None, Some(Speed { gain: 2.0, loss: 0.0 })));
        let learned = Learned::of(&steps, Some(30.0)).cool.unwrap();
        // It loses nothing while it's warmer outside: that much more the heat pump does.
        assert!((learned.gain - (2.0 + 2.0 * learned.loss)).abs() < 0.01, "{learned:?}");
        assert_eq!(Learned::of(&[], Some(3.0)), Learned::default());
    }
}
