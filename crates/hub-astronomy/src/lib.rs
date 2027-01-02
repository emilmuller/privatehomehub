//! What there is to see in the sky from a place on Earth, and where to look. No I/O, no clock and no database.
//!
//! - [`between`] finds what is worth looking up for: eclipses, meteor showers, planets that meet, a big moon, and the
//!   days when the sun turns around or stays away.
//! - [`View`] knows where everything stands at a moment, so that apps can draw it.
//! - [`Room`] finds a place for the names in such a picture.
//! - [`aurora`] knows how far south the northern lights come, and how far north the southern ones.

mod almanac;
mod aurora;
mod bodies;
mod eclipses;
mod lens;
mod meetings;
mod meteors;
mod names;
mod night;
mod seasons;
mod stars;
mod words;

pub use aurora::{aurora, magnetic_latitude};
pub use bodies::*;
use hub_protocol::sky::{SkyScene, SkyTarget};
use hub_words::Region;
use jiff::{Timestamp, ToSpan, civil::Date, tz::TimeZone};
pub use lens::Lens;
pub use names::{Named, Room};
pub use stars::*;
pub use words::{compass, where_to_look};

/// Somewhere on Earth, in degrees north and east, with the clocks people have there.
#[derive(Debug, Clone)]
pub struct Place {
    pub latitude: f64,
    pub longitude: f64,
    pub zone: TimeZone,
    /// How whoever reads about it writes times.
    pub region: Region,
}

impl Place {
    pub fn view(&self, at: Timestamp) -> View {
        View::new(at, self.latitude, self.longitude)
    }

    pub fn day(&self, at: Timestamp) -> Date {
        self.zone.to_datetime(at).date()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Eclipse,
    Meteors,
    /// Planets close to each other or to the moon, and when each is at its best.
    Planets,
    /// The biggest one of the year, or a second full one in a month.
    Moon,
    /// The longest and the shortest day, the midnight sun, the polar night, and noon without shadows.
    Sun,
}

/// Something to look up for.
#[derive(Debug, Clone, PartialEq)]
pub struct SkyEvent {
    pub kind: Kind,
    pub title: String,
    /// One emoji.
    pub icon: &'static str,
    /// Rare or grand enough to stay up for. The others are good to know when somebody is outside anyway.
    pub is_big: bool,
    /// As long as it can be seen from here.
    pub from: Timestamp,
    pub until: Timestamp,
    pub best: Timestamp,
    /// The exact time, for something that is only a moment.
    pub moment: Option<Timestamp>,
    /// The most important thing in a few words, such as `Low in the west around 19:57`. The times are those on the clocks
    /// of the place. Empty when there is nowhere to look.
    pub hint: String,
    /// The rest, in a sentence or two.
    pub words: String,
    /// What it is about, to point at. The first one is the easiest to find.
    pub shows: Vec<Target>,
}

impl SkyEvent {
    /// For apps to draw. The sun by day needs no picture, unless something covers it.
    pub fn scene(&self, place: &Place) -> Option<SkyScene> {
        let time_zone = place.zone.iana_name().unwrap_or("UTC").into();
        let shows = self.shows.iter().map(|target| match *target {
            Target::Body(body) => SkyTarget::Body { body },
            Target::Radiant(Point { ascension, declination }) => {
                SkyTarget::Radiant { ascension: ascension.to_degrees(), declination: declination.to_degrees() }
            }
        });
        (self.kind != Kind::Sun).then(|| SkyScene {
            latitude: place.latitude,
            longitude: place.longitude,
            time_zone,
            from: self.from,
            until: self.until,
            best: self.best,
            shows: shows.collect(),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Target {
    Body(Body),
    /// Where the shooting stars seem to come from.
    Radiant(Point),
}

impl From<SkyTarget> for Target {
    fn from(target: SkyTarget) -> Self {
        match target {
            SkyTarget::Body { body } => Self::Body(body),
            SkyTarget::Radiant { ascension, declination } => Self::Radiant(Point::new(ascension, declination)),
        }
    }
}

impl Target {
    pub fn direction(self, view: &View) -> Direction {
        match self {
            Self::Body(body) => view.look_at(body),
            Self::Radiant(point) => view.direction(point),
        }
    }
}

/// Everything that is best seen from a place between two days, the second not included, in the order it begins.
pub fn between(from: Date, to: Date, place: &Place) -> Vec<SkyEvent> {
    if from >= to {
        return vec![];
    }
    // Something can be best seen the day before the moment it is about, or after it.
    let (early, late) = (from.saturating_sub(1.day()), to.saturating_add(1.day()));
    let mut found = eclipses::between(early, late, place);
    found.extend(meteors::between(early, late, place));
    found.extend(meetings::between(early, late, place));
    found.extend(seasons::between(early, late, place));
    found.retain(|event| (from..to).contains(&place.day(event.best)));
    found.sort_by_key(|event| (event.from, !event.is_big));
    found
}
