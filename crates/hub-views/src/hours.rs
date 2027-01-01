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

/// Things that share their words, because they are on at the same time and there is no room for the words of each. Most
/// are alone.
#[derive(Debug, Clone, PartialEq)]
pub struct Together {
    pub bars: Vec<Bar>,
    /// How many of its bars are below each other.
    pub lanes: usize,
    /// Where all of them are, and their words.
    pub place: Place,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bar {
    /// Which of the things it is.
    pub thing: usize,
    pub lane: usize,
    pub left: f32,
    pub width: f32,
}

/// The same as [`arrange`] with room for only so many lanes. If that is not enough, all of it goes into one: things at the
/// same time are next to each other there with their names in one line, and words are cut off or left out where there is
/// next to no room for them.
pub fn arrange_within(lanes: usize, things: &[((f32, f32), Words)], scale: Scale) -> (Vec<Together>, usize) {
    let (places, taken) = arrange(things, scale);
    if taken > lanes {
        return (in_one_lane(things, scale), 1);
    }
    let alone = |(thing, place): (usize, Place)| {
        let bar = Bar { thing, lane: 0, left: place.left, width: place.width };
        Together { bars: vec![bar], lanes: 1, place }
    };
    (places.into_iter().enumerate().map(alone).collect(), taken)
}

fn in_one_lane(things: &[((f32, f32), Words)], scale: Scale) -> Vec<Together> {
    /// Less than this says nothing.
    const SHORTEST: f32 = 40.;
    let mut bars: Vec<Bar> = things
        .iter()
        .enumerate()
        .map(|(thing, ((from, until), _))| {
            let left = scale.x(*from);
            Bar { thing, lane: 0, left, width: (scale.x(*until) - left).max(LEAST) }
        })
        .collect();
    bars.sort_by(|one, other| one.left.total_cmp(&other.left));
    let mut groups: Vec<Vec<Bar>> = Vec::new();
    let end = |group: &[Bar]| group.iter().map(|bar| bar.left + bar.width).fold(0., f32::max);
    for bar in bars {
        match groups.last_mut().filter(|group| bar.left < end(group)) {
            Some(group) => group.push(bar),
            None => groups.push(vec![bar]),
        }
    }
    let begins: Vec<f32> = groups.iter().map(|group| group[0].left).collect();
    let mut taken = 0.;
    let together = groups.into_iter().enumerate().map(|(index, mut bars)| {
        let mut lanes: Vec<Vec<(f32, f32)>> = Vec::new();
        for bar in &mut bars {
            bar.lane = into_lane(&mut lanes, (bar.left, bar.left + bar.width));
        }
        let left = bars[0].left;
        let width = end(&bars) - left;
        let is_alone = bars.len() == 1;
        let sum = |wide: fn(&Words) -> f32| bars.iter().map(|bar| wide(&things[bar.thing].1)).sum::<f32>();
        let (name, with_time) = (sum(|words| words.name), sum(|words| words.with_time));
        let next = begins.get(index + 1).map_or(scale.width, |next| next - GAP);
        let (before, after) = (left - taken - GAP, next - left - width - GAP);
        let (side, room) = match () {
            () if name == 0. || is_alone && name <= width => (Side::Within, 0.),
            () if with_time <= after => (Side::After, with_time),
            () if with_time <= before => (Side::Before, with_time),
            () if after.max(before) < if is_alone { SHORTEST.max(width) } else { SHORTEST } => (Side::Within, 0.),
            () if after >= before => (Side::After, after),
            () => (Side::Before, before),
        };
        taken = left + width + if side == Side::After { GAP + room } else { 0. };
        let has_time = side != Side::Within || with_time <= width;
        Together { bars, lanes: lanes.len(), place: Place { lane: 0, left, width, words: side, has_time, room } }
    });
    together.collect()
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
    fn words_find_room_in_one_lane() {
        let seen = |lanes: usize, things: &[_]| -> Vec<(Vec<usize>, Side, f32)> {
            let (groups, _) = arrange_within(lanes, things, DAY);
            let things = |group: &Together| group.bars.iter().map(|bar| bar.thing).collect();
            groups.iter().map(|group| (things(group), group.place.words, group.place.room)).collect()
        };
        // Half an hour is 50 wide. The second one has more room before it than after it.
        let things = [((11., 12.), words(60.)), ((8., 8.5), words(200.)), ((8.7, 10.), words(60.))];
        assert_eq!(seen(2, &things)[1], (vec![1], Side::After, 200.), "there is a second lane for the long name");
        let one = [(vec![1], Side::Before, 96.), (vec![2], Side::Within, 0.), (vec![0], Side::Within, 0.)];
        assert_eq!(seen(1, &things), one);
    }

    #[test]
    fn what_is_on_at_the_same_time_shares_its_words() {
        let things = [((9., 15.), words(80.)), ((9., 10.), words(70.)), ((17., 18.), words(60.))];
        let (groups, lanes) = arrange_within(1, &things, DAY);
        assert_eq!((lanes, groups.len(), groups[0].lanes), (1, 2, 2));
        let bars: Vec<_> = groups[0].bars.iter().map(|bar| (bar.thing, bar.lane, bar.left, bar.width)).collect();
        assert_eq!(bars, [(0, 0, 200., 600.), (1, 1, 200., 100.)]);
        assert_eq!((groups[0].place.words, groups[0].place.room), (Side::After, 150.));
        assert_eq!(arrange_within(2, &things, DAY).0.len(), 3, "each has its own words where there is room");
    }

    #[test]
    fn nights_are_shown_when_something_is_on() {
        let quiet = Scale::around([(8., 9.)].into_iter(), 100.);
        let late = Scale::around([(5.5, 6.), (22., 24.)].into_iter(), 100.);
        assert_eq!((quiet.first, quiet.last, late.first, late.last), (7, 22, 5, 24));
    }
}
