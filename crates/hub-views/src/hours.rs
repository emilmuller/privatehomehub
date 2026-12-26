//! The day as one line from left to right: where things are in it, and where their words go. Draws nothing.

use hub_protocol::calendar::Occurrence;
use jiff::{Timestamp, civil::Date, tz::TimeZone};

/// Between two things in one lane.
const GAP: f32 = 4.;
/// Something short can still be seen and hit.
const LEAST: f32 = 6.;

/// The hour of a moment on a day, such as 14.25. What is before or after that day is at its edge.
pub fn hour_on(day: Date, moment: Timestamp, zone: &TimeZone) -> f32 {
    let local = zone.to_datetime(moment);
    match local.date() {
        date if date < day => 0.,
        date if date > day => 24.,
        _ => f32::from(local.hour()) + f32::from(local.minute()) / 60.,
    }
}

/// From when to when something is on during a day, in hours.
pub fn span(day: Date, occurrence: &Occurrence, zone: &TimeZone) -> (f32, f32) {
    (hour_on(day, occurrence.starts_at, zone), hour_on(day, occurrence.ends_at, zone))
}

/// The hours that are shown, and how wide they are together.
#[derive(Clone, Copy)]
pub struct Scale {
    pub first: u8,
    pub last: u8,
    pub width: f32,
}

impl Scale {
    /// The hours that people are awake, and more if something is on at night.
    pub fn around(spans: impl Iterator<Item = (f32, f32)>, width: f32) -> Self {
        let (mut first, mut last) = (7_u8, 22_u8);
        for (from, until) in spans {
            first = first.min(from.floor() as u8);
            last = last.max(until.ceil() as u8);
        }
        Self { first, last: last.min(24), width }
    }

    pub fn hour(&self) -> f32 {
        self.width / f32::from(self.last - self.first)
    }

    pub fn x(&self, hour: f32) -> f32 {
        ((hour - f32::from(self.first)) * self.hour()).clamp(0., self.width)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The words fit into it.
    Within,
    After,
    Before,
}

/// How wide the words of something are.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Words {
    pub name: f32,
    /// With the time before it.
    pub with_time: f32,
}

/// Where something goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub lane: usize,
    /// The bar that shows how long it takes.
    pub left: f32,
    pub width: f32,
    pub words: Side,
    /// Whether the time stands before the name. The bar shows it as well, so the name is what stays.
    pub has_time: bool,
    /// The room for the words beside it.
    pub room: f32,
}

/// Finds a place for everything, given from when to when it is and how wide its words are. Names that are too long for
/// their bar stand beside it, and nothing ever covers something else.
pub fn arrange(things: &[((f32, f32), Words)], scale: Scale) -> (Vec<Place>, usize) {
    let mut lanes: Vec<Vec<(f32, f32)>> = Vec::new();
    let places = things.iter().map(|&((from, until), words)| {
        let left = scale.x(from);
        let width = (scale.x(until) - left).max(LEAST);
        let after = scale.width - left - width - GAP;
        let (side, room) = match () {
            () if words.name <= width => (Side::Within, 0.),
            () if words.with_time <= after => (Side::After, words.with_time),
            () if words.with_time <= left - GAP => (Side::Before, words.with_time),
            // Nowhere is enough room, so they are cut off where there is most.
            () if width >= after.max(left) => (Side::Within, 0.),
            () if after >= left => (Side::After, after),
            () => (Side::Before, left - GAP),
        };
        let taken = match side {
            Side::Within => (left, left + width),
            Side::After => (left, left + width + GAP + room),
            Side::Before => (left - GAP - room, left + width),
        };
        let lane = into_lane(&mut lanes, taken);
        let has_time = side != Side::Within || words.with_time <= width;
        Place { lane, left, width, words: side, has_time, room }
    });
    let places = places.collect();
    (places, lanes.len())
}

/// The first lane that has nothing there yet.
fn into_lane(lanes: &mut Vec<Vec<(f32, f32)>>, (from, until): (f32, f32)) -> usize {
    let is_free = |lane: &Vec<(f32, f32)>| lane.iter().all(|(a, b)| until + GAP <= *a || *b + GAP <= from);
    let lane = lanes.iter().position(is_free).unwrap_or_else(|| {
        lanes.push(Vec::new());
        lanes.len() - 1
    });
    lanes[lane].push((from, until));
    lane
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: Scale = Scale { first: 7, last: 22, width: 1500. };

    fn words(with_time: f32) -> Words {
        Words { name: with_time - 40., with_time }
    }

    #[test]
    fn words_stand_where_there_is_room_for_them() {
        // Two hours are 200 wide. In the evening there is only room before it.
        let (places, lanes) = arrange(
            &[
                ((8., 10.), words(150.)),
                ((12., 12.5), words(150.)),
                ((21., 21.5), words(150.)),
                ((0., 24.), words(90.)),
            ],
            DAY,
        );
        let sides: Vec<_> = places.iter().map(|place| place.words).collect();
        assert_eq!(sides, [Side::Within, Side::After, Side::Before, Side::Within]);
        assert_eq!((places[1].left, places[1].width), (500., 50.));
        // What lasts all day has a lane to itself.
        assert_eq!((lanes, places[3].lane, places[3].width), (2, 1, 1500.));
    }

    #[test]
    fn a_bar_with_little_room_shows_only_the_name() {
        let (places, _) =
            arrange(&[((8., 9.), words(130.)), ((12., 13.), words(100.)), ((16., 17.), words(150.))], DAY);
        let shown: Vec<_> = places.iter().map(|place| (place.words, place.has_time)).collect();
        assert_eq!(shown, [(Side::Within, false), (Side::Within, true), (Side::After, true)]);
    }

    #[test]
    fn nothing_covers_something_else() {
        // The words of the first reach into the second.
        let (places, lanes) =
            arrange(&[((8., 8.5), words(200.)), ((9., 10.), words(60.)), ((11., 12.), words(60.))], DAY);
        assert_eq!((lanes, places[0].lane, places[1].lane, places[2].lane), (2, 0, 1, 0));
    }

    #[test]
    fn nights_are_shown_when_something_is_on() {
        let quiet = Scale::around([(8., 9.)].into_iter(), 100.);
        let late = Scale::around([(5.5, 6.), (22., 24.)].into_iter(), 100.);
        assert_eq!((quiet.first, quiet.last, late.first, late.last), (7, 22, 5, 24));
    }
}
