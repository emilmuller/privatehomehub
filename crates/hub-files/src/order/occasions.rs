//! Which photos belong together because of when and where somebody took them. Only looks at times and places, so it is
//! done with a whole life of photos in a moment.

use std::{
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
};

use hub_places::{Atlas, Place};
use jiff::{SignedDuration, Timestamp, ToSpan, civil::Date};
use uuid::Uuid;

type At = (f64, f64);

/// Closer than this to where somebody lives is not a trip.
const NEAR_HOME: f64 = 40.;
const HOUR: i64 = 3600;
/// So long after the last photo, a trip is over.
const TRIP_PAUSE: SignedDuration = SignedDuration::from_hours(60);
/// And so long after the last photo, a party is.
const PARTY_PAUSE: SignedDuration = SignedDuration::from_hours(5);
/// Fewer photos are not worth an album, as far as the hub can tell.
const FEWEST: usize = 8;
/// So many are enough for the AI to see whether they are worth one.
pub const FEW: usize = 5;

#[derive(Debug, Clone)]
pub struct Shot {
    pub item: Uuid,
    /// Who brought it. Each person is somewhere else.
    pub by: Uuid,
    pub at: Timestamp,
    pub day: Date,
    pub place: Option<At>,
}

#[derive(Debug, Clone)]
pub struct Occasion {
    /// In the order in which they were taken.
    pub shots: Vec<Shot>,
    pub is_trip: bool,
}

impl Occasion {
    pub fn first(&self) -> &Shot {
        self.shots.first().expect("an occasion has photos")
    }

    pub fn last(&self) -> &Shot {
        self.shots.last().expect("an occasion has photos")
    }

    /// Another number for other photos.
    pub fn mark(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.shots.iter().for_each(|shot| (shot.item, shot.at, shot.place.is_some()).hash(&mut hasher));
        hasher.finish()
    }

    /// A stop on the way to work is not a trip, but a day in another city is.
    fn is_long(&self) -> bool {
        let (count, long) = (self.shots.len(), self.last().at.duration_since(self.first().at).as_secs());
        count >= FEW && long > 14 * HOUR || count >= 2 * FEWEST && long > 2 * HOUR
    }

    fn places(&self) -> impl Iterator<Item = At> {
        self.shots.iter().filter_map(|shot| shot.place)
    }

    fn add(&mut self, other: Self) {
        self.shots.extend(other.shots);
        self.shots.sort_by_key(|shot| (shot.at, shot.item));
    }

    /// Where a trip went: the city if it was one, or else the region or the country.
    pub fn destination(&self, atlas: &Atlas) -> Option<String> {
        // A thousand photos of one beach are one place.
        let mut spots: HashMap<(i32, i32), (At, usize)> = HashMap::new();
        for at in self.places() {
            let spot = ((at.0 * 20.).round() as i32, (at.1 * 20.).round() as i32);
            spots.entry(spot).or_insert((at, 0)).1 += 1;
        }
        let towns: Vec<(Place, f64)> = spots
            .into_values()
            // The hundredth photo of the same place says less than the first.
            .filter_map(|(at, count)| Some((atlas.name(at.0, at.1)?, (count as f64).sqrt())))
            .collect();
        let share = |name: fn(&Place) -> &str| {
            let mut votes: HashMap<&str, f64> = HashMap::new();
            for (place, weight) in &towns {
                *votes.entry(name(place)).or_default() += weight;
            }
            let all: f64 = votes.values().sum();
            let mut votes: Vec<_> = votes.into_iter().filter(|(name, _)| !name.is_empty()).collect();
            votes.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(b.0)));
            votes.into_iter().map(move |(name, votes)| (name.to_owned(), votes / all)).collect::<Vec<_>>()
        };
        let most = |name| share(name).into_iter().next().filter(|(_, share)| *share >= 0.6).map(|(name, _)| name);
        let countries = || match share(|place| &place.country).as_slice() {
            [] => None,
            [(only, _)] => Some(only.clone()),
            [(first, _), (second, share), ..] if *share >= 0.25 => Some(format!("{first} and {second}")),
            [(first, _), ..] => Some(first.clone()),
        };
        most(|place| &place.town).or_else(|| most(|place| &place.region)).or_else(countries)
    }
}

/// How far two places are from each other in kilometers. Good enough for this.
fn km(a: At, b: At) -> f64 {
    let across = (a.1 - b.1 + 540.).rem_euclid(360.) - 180.;
    let narrow = f64::midpoint(a.0, b.0).to_radians().cos();
    (across * narrow).hypot(a.0 - b.0) * 111.2
}

/// Where people live, going by where they take photos on the most days. `known` is where the hub is.
fn homes(shots: &[Shot], known: Option<At>) -> Vec<At> {
    let mut days: HashMap<(i32, i32), (At, HashSet<Date>)> = HashMap::new();
    for (at, day) in shots.iter().filter_map(|shot| Some((shot.place?, shot.day))) {
        let area = ((at.0 * 4.).round() as i32, (at.1 * 4.).round() as i32);
        days.entry(area).or_insert_with(|| (at, HashSet::new())).1.insert(day);
    }
    let most = days.values().map(|(_, days)| days.len()).max().unwrap_or_default();
    // Two weeks at the same beach do not make it a home, but grandma's town every other weekend is like one.
    let often = days.into_values().filter(|(_, days)| {
        let mut months: Vec<_> = days.iter().map(|day| (day.year(), day.month())).collect();
        months.sort_unstable();
        months.dedup();
        months.len() >= 4 && days.len() * 4 >= most
    });
    known.into_iter().chain(often.map(|(at, _)| at)).collect()
}

/// `shots` must be in the order in which they were taken.
pub fn find(shots: &[Shot], home: Option<At>) -> Vec<Occasion> {
    let mut people: HashMap<Uuid, Vec<Shot>> = HashMap::new();
    for shot in shots {
        people.entry(shot.by).or_default().push(shot.clone());
    }
    let mut away: Vec<Occasion> = Vec::new();
    let mut rest: Vec<Shot> = Vec::new();
    for shots in people.into_values() {
        // Who has never told where they live could have been at home on every photo.
        let homes = homes(&shots, home);
        let (own, others) = if homes.is_empty() { (Vec::new(), shots) } else { trips_of(shots, &homes) };
        rest.extend(others);
        away.extend(own);
    }
    away.sort_by_key(|trip| (trip.first().at, trip.first().item));
    let mut trips: Vec<Occasion> = Vec::new();
    for trip in away {
        // A family travels together, and each of them may only have taken a few photos.
        let together = |other: &Occasion| {
            let overlap = trip.first().at <= other.last().at && other.first().at <= trip.last().at;
            overlap && trip.places().step_by(5).any(|a| other.places().step_by(5).any(|b| km(a, b) < 100.))
        };
        match trips.iter_mut().rev().find(|other| together(other)) {
            Some(other) => other.add(trip),
            None => trips.push(trip),
        }
    }
    let (trips, stops): (Vec<_>, Vec<_>) = trips.into_iter().partition(Occasion::is_long);
    rest.extend(stops.into_iter().flat_map(|stop| stop.shots));
    rest.sort_by_key(|shot| (shot.at, shot.item));
    let parties = rest.chunk_by(|a, b| b.at.duration_since(a.at) < PARTY_PAUSE);
    let parties = parties.map(|shots| Occasion { shots: shots.to_vec(), is_trip: false });
    let mut all: Vec<_> = trips.into_iter().chain(parties).collect();
    all.sort_by_key(|occasion| (occasion.first().at, occasion.first().item));
    all
}

/// Leaves out what was there `before`, going by its mark. What is no more than `near` days from something new stays,
/// because the two may belong together.
pub fn changed(mut all: Vec<Occasion>, before: &HashSet<u64>, near: i32) -> Vec<Occasion> {
    if before.is_empty() {
        return all;
    }
    let days = |one: &Occasion| (one.first().day, one.last().day);
    let new: Vec<_> = all.iter().filter(|one| !before.contains(&one.mark())).map(days).collect();
    all.retain(|one| {
        let (first, last) = days(one);
        let is_near = |(from, to): &(Date, Date)| {
            *from <= last.saturating_add(near.days()) && first <= to.saturating_add(near.days())
        };
        new.iter().any(is_near)
    });
    all
}

/// Each time that one person was away from home, however short, and everything else.
fn trips_of(shots: Vec<Shot>, homes: &[At]) -> (Vec<Occasion>, Vec<Shot>) {
    let away = |shot: &Shot| shot.place.map(|at| homes.iter().all(|home| km(at, *home) > NEAR_HOME));
    // From the first to the last photo away from home, with no photo at home in between.
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut is_open = false;
    for (n, shot) in shots.iter().enumerate() {
        match away(shot) {
            Some(true) => match spans.last_mut() {
                // Everything since then was taken by a camera without a place.
                Some(span) if is_open && shot.at.duration_since(shots[n - 1].at) < TRIP_PAUSE => span.1 = n,
                _ => spans.push((n, n)),
            },
            Some(false) => {}
            // A camera does not know where it is.
            None => continue,
        }
        is_open = away(shot) == Some(true);
    }
    let (mut trips, mut rest) = (Vec::new(), Vec::new());
    let mut spans = spans.into_iter().peekable();
    let mut now: Vec<Shot> = Vec::new();
    for (n, shot) in shots.into_iter().enumerate() {
        match spans.peek() {
            Some((first, last)) if n >= *first => {
                now.push(shot);
                if n == *last {
                    trips.push(Occasion { shots: std::mem::take(&mut now), is_trip: true });
                    spans.next();
                }
            }
            _ => rest.push(shot),
        }
    }
    (trips, rest)
}

/// Whether there is enough for an album, even if nobody has looked at it.
pub fn is_large(count: usize) -> bool {
    count >= FEWEST
}

/// What to call something that happened then, if its name does not already say it: "Rome 2026".
pub fn with_year(name: &str, last: Date) -> String {
    let year = last.year().to_string();
    if name.contains(&year) { name.to_owned() } else { format!("{name} {year}") }
}

/// The same, for those who go there more than once a year: "Rome, May 2026".
pub fn with_months(name: &str, first: Date, last: Date) -> String {
    let name = name.strip_suffix(&format!(" {}", last.year())).unwrap_or(name);
    match first.month() == last.month() {
        true => format!("{name}, {}", last.strftime("%B %Y")),
        false if first.year() == last.year() => {
            format!("{name}, {} to {}", first.strftime("%B"), last.strftime("%B %Y"))
        }
        false => format!("{name}, {} to {}", first.strftime("%B %Y"), last.strftime("%B %Y")),
    }
}

#[cfg(test)]
mod tests {
    use jiff::{civil::DateTime, tz::TimeZone};

    use super::*;

    const OSLO: At = (59.91, 10.75);
    const ROME: At = (41.89, 12.49);

    struct Life {
        shots: Vec<Shot>,
        by: Uuid,
    }

    impl Life {
        /// `count` photos in the hours after some moment.
        fn take(&mut self, from: &str, count: usize, place: Option<At>) {
            let from: DateTime = from.parse().unwrap();
            for n in 0..count {
                let at = from.checked_add((n as i64 * 7).minutes()).unwrap();
                self.shots.push(Shot {
                    item: Uuid::from_u128(self.shots.len() as u128),
                    by: self.by,
                    at: TimeZone::UTC.to_timestamp(at).unwrap(),
                    day: at.date(),
                    place: place.map(|at| (at.0 + n as f64 * 0.001, at.1)),
                });
            }
        }
    }

    fn a_year_in_oslo() -> Life {
        let mut life = Life { shots: Vec::new(), by: Uuid::from_u128(1000) };
        for month in 1..=12 {
            for day in [4, 11, 19] {
                life.take(&format!("2026-{month:02}-{day:02}T12:00"), 3, Some(OSLO));
            }
        }
        life
    }

    fn found(life: &mut Life) -> Vec<Occasion> {
        life.shots.sort_by_key(|shot| shot.at);
        find(&life.shots, None).into_iter().filter(|one| is_large(one.shots.len())).collect()
    }

    #[test]
    fn a_trip_to_rome() {
        let mut life = a_year_in_oslo();
        life.take("2026-05-13T10:00", 20, Some(ROME));
        // A camera without a place, and a day without photos.
        life.take("2026-05-14T10:00", 10, None);
        life.take("2026-05-16T10:00", 5, Some(ROME));
        let occasions = found(&mut life);
        let [trip] = occasions.as_slice() else { panic!("{} occasions", occasions.len()) };
        assert_eq!((trip.is_trip, trip.shots.len()), (true, 35));
        let name = trip.destination(&Atlas::open()).unwrap();
        assert_eq!(with_year(&name, trip.last().day), "Rome 2026");
    }

    #[test]
    fn a_family_travels_through_a_country_together() {
        let mut life = a_year_in_oslo();
        let route = [("20", (55.95, -3.19)), ("21", (56.82, -5.1)), ("22", (57.41, -6.19)), ("23", (57.48, -4.22))];
        for (day, at) in route {
            life.take(&format!("2026-07-{day}T09:00"), 9, Some(at));
        }
        life.by = Uuid::from_u128(1001);
        for month in 1..=6 {
            life.take(&format!("2026-{month:02}-06T12:00"), 3, Some(OSLO));
        }
        life.take("2026-07-21T09:00", 30, Some(route[1].1));
        let occasions = found(&mut life);
        assert_eq!(occasions.iter().map(|one| one.shots.len()).collect::<Vec<_>>(), [66]);
        assert_eq!(occasions[0].destination(&Atlas::open()).unwrap(), "Scotland");
    }

    #[test]
    fn each_of_a_family_only_took_a_few() {
        let mut life = a_year_in_oslo();
        for person in 0..3 {
            life.by = Uuid::from_u128(2000 + person);
            for day in 12..16 {
                life.take(&format!("2026-05-{day}T{:02}:00", 10 + 2 * person), 1, Some(ROME));
            }
        }
        // A stop on the way to work.
        life.take("2026-06-02T08:00", 9, Some((60.8, 11.07)));
        life.shots.sort_by_key(|shot| shot.at);
        let occasions: Vec<_> = find(&life.shots, Some(OSLO)).into_iter().filter(|one| one.shots.len() > 3).collect();
        assert_eq!(
            occasions.iter().map(|one| (one.is_trip, one.shots.len())).collect::<Vec<_>>(),
            [(true, 12), (false, 9)]
        );
    }

    #[test]
    fn a_party_at_home_is_no_trip() {
        let mut life = a_year_in_oslo();
        life.take("2026-03-08T14:00", 25, Some(OSLO));
        // Nobody knows where these are.
        life.take("2026-09-08T14:00", 25, None);
        let occasions = found(&mut life);
        assert_eq!(occasions.iter().map(|one| (one.is_trip, one.shots.len())).collect::<Vec<_>>(), [(false, 25); 2]);
        assert_eq!(occasions[0].first().day, "2026-03-08".parse().unwrap());
    }

    #[test]
    fn names_with_a_time() {
        let day = |text: &str| text.parse::<Date>().unwrap();
        assert_eq!(with_year("Christmas 2026", day("2026-12-26")), "Christmas 2026");
        assert_eq!(with_year("Bali", day("2026-07-10")), "Bali 2026");
        assert_eq!(with_months("Bali 2026", day("2026-06-28"), day("2026-07-10")), "Bali, June to July 2026");
        assert_eq!(
            with_months("Bali 2026", day("2025-12-28"), day("2026-01-10")),
            "Bali, December 2025 to January 2026"
        );
    }

    #[test]
    fn looks_again_only_near_what_is_new() {
        let mut life = a_year_in_oslo();
        let before = find(&life.shots, None).iter().map(Occasion::mark).collect();
        assert!(changed(find(&life.shots, None), &before, 4).is_empty());

        life.take("2026-05-13T18:00", 3, Some(OSLO));
        life.shots.sort_by_key(|shot| shot.at);
        let days: Vec<Date> = changed(find(&life.shots, None), &before, 4).iter().map(|one| one.first().day).collect();
        assert_eq!(days, ["2026-05-11", "2026-05-13"].map(|day| day.parse().unwrap()));
    }
}
