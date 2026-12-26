//! What the AI designs itself, when no ready-made [`Part`] shows something the way it should be seen.
//!
//! The AI writes HTML with Tailwind classes, because that is what models know best. The hub reads it and sends only this:
//! boxes, words, icons, photos and shapes, each with a look that is plain data. So an app never sees HTML, there is nothing
//! in a design that could run or fetch something, and every app can draw it with what it has.
//!
//! Everything is measured in points and grows with the size of the text that somebody chose.

use std::{collections::BTreeMap, fmt, str::FromStr};

use jiff::{Timestamp, tz::TimeZone};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use uuid::Uuid;

use crate::screens::{Act, Part};

/// One box, with what is in it. At most one of `words`, `icon`, `photo`, `drawing` and `part` is there, and only a box
/// without any of them has something `inside`. An app that does not know a kind yet leaves room for it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Node {
    #[serde(skip_serializing_if = "is_plain")]
    pub inside: Vec<Node>,
    #[serde(skip_serializing_if = "is_plain")]
    pub words: Vec<Span>,
    /// The name of an icon in `hub-icons`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub photo: Option<Photo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drawing: Option<Drawing>,
    /// Something ready-made, such as an event of the calendar.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<Box<Part>>,

    #[serde(skip_serializing_if = "is_plain")]
    pub place: Place,
    #[serde(skip_serializing_if = "is_plain")]
    pub paint: Paint,
    #[serde(skip_serializing_if = "is_plain")]
    pub text: Type,
    /// What is different while the pointer is over it.
    #[serde(skip_serializing_if = "is_plain")]
    pub over: Paint,
    /// What is different while the pointer is over the closest box around it that is a [`Self::group`].
    #[serde(skip_serializing_if = "is_plain")]
    pub over_group: Paint,
    #[serde(skip_serializing_if = "is_plain")]
    pub pressed: Paint,
    #[serde(skip_serializing_if = "is_plain")]
    pub group: bool,
    /// How far it is turned to the right, in degrees. Only icons and drawings can be.
    #[serde(skip_serializing_if = "is_plain")]
    pub turned: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub moves: Option<Moves>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub press: Option<Act>,
    /// The action that takes back what a press did. The app offers it afterwards.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub undo: Option<Act>,
    /// Appears next to the pointer, and is what a screen reader says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
}

fn is_plain<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// Words that all look the same, in a line with others that may not.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Span {
    pub text: String,
    /// The app writes these words itself, and keeps them right. `text` is what they were when the hub looked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live: Option<LiveText>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Ink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub back: Option<Ink>,
    #[serde(skip_serializing_if = "is_plain")]
    pub italic: bool,
    #[serde(skip_serializing_if = "is_plain")]
    pub underline: bool,
    #[serde(skip_serializing_if = "is_plain")]
    pub strike: bool,
    #[serde(skip_serializing_if = "is_plain")]
    pub mono: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub press: Option<Act>,
}

/// Words about the time, which change while somebody looks at them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveText {
    /// How long it is until then, such as `3 days` or `04:12`. Nothing is left once it is over.
    Until { at: Timestamp, part: Option<TimePart> },
    /// How long ago it was, such as `5 minutes ago`.
    Since(Timestamp),
    /// What time it is there.
    Clock { zone: String, seconds: bool },
}

/// One number of a countdown, for a design that shows each of them in a box of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimePart {
    Days,
    Hours,
    Minutes,
    Seconds,
    /// All of it in words and without the seconds, such as `4 min`, for a bus or a visit.
    Rough,
}

impl LiveText {
    /// The words right now, and in how many milliseconds they can be different.
    pub fn now(&self, now: Timestamp) -> (String, u64) {
        let (words, every) = self.say(now);
        let (now, every) = (now.as_millisecond(), every * 1000);
        let changes = match self {
            Self::Until { at, .. } => {
                // A second that has begun still counts.
                let left = (at.as_millisecond() - now).max(0) + 999;
                if left < every {
                    return (words, u64::MAX);
                }
                left % every + 1
            }
            Self::Since(then) => every - (now - then.as_millisecond()).max(0) % every,
            Self::Clock { .. } => every - now.rem_euclid(every),
        };
        (words, changes as u64)
    }

    /// Whether it changes with every second right now. Everything after it would tremble then if its digits were not all as
    /// wide as each other.
    pub fn ticks(&self, now: Timestamp) -> bool {
        self.say(now).1 == 1
    }

    /// The words right now, and how many seconds there are from one change to the next. A
    /// number and its unit are never on two lines.
    fn say(&self, now: Timestamp) -> (String, i64) {
        const MINUTE: i64 = 60;
        const HOUR: i64 = 60 * MINUTE;
        const DAY: i64 = 24 * HOUR;
        match self {
            Self::Until { at, part } => {
                // Counts down to zero at the very moment, so a second that has begun still counts.
                let seconds = ((at.as_millisecond() - now.as_millisecond()).max(0) + 999) / 1000;
                let (days, hours, minutes) = (seconds / DAY, seconds / HOUR % 24, seconds / MINUTE % 60);
                match part {
                    Some(TimePart::Days) => (days.to_string(), DAY),
                    Some(TimePart::Hours) => (format!("{hours:02}"), HOUR),
                    Some(TimePart::Minutes) => (format!("{minutes:02}"), MINUTE),
                    Some(TimePart::Seconds) => (format!("{:02}", seconds % 60), 1),
                    _ if days > 1 => (format!("{days}\u{a0}days"), DAY),
                    _ if days == 1 && hours > 0 => (format!("1\u{a0}day {hours}\u{a0}h"), HOUR),
                    _ if days == 1 => ("1\u{a0}day".into(), HOUR),
                    Some(TimePart::Rough) => match (hours, minutes) {
                        (0, 0) => ("now".into(), MINUTE),
                        (0, _) => (format!("{minutes}\u{a0}min"), MINUTE),
                        (_, 0) => (format!("{hours}\u{a0}h"), MINUTE),
                        _ => (format!("{hours}\u{a0}h {minutes}\u{a0}min"), MINUTE),
                    },
                    None if hours > 0 => (format!("{hours}:{minutes:02}:{:02}", seconds % 60), 1),
                    None => (format!("{minutes:02}:{:02}", seconds % 60), 1),
                }
            }
            Self::Since(then) => {
                let seconds = ((now.as_millisecond() - then.as_millisecond()) / 1000).max(0);
                let words = |count: i64, one: &str, many: &str| {
                    if count == 1 { format!("1 {one} ago") } else { format!("{count} {many} ago") }
                };
                match seconds {
                    0..MINUTE => ("just now".to_owned(), MINUTE),
                    MINUTE..HOUR => (words(seconds / MINUTE, "minute", "minutes"), MINUTE),
                    HOUR..DAY => (words(seconds / HOUR, "hour", "hours"), HOUR),
                    _ => (words(seconds / DAY, "day", "days"), DAY),
                }
            }
            Self::Clock { zone, seconds } => {
                let zone = TimeZone::get(zone).unwrap_or(TimeZone::UTC);
                let time = now.to_zoned_datetime(zone).time();
                let words = format!("{:02}:{:02}", time.hour(), time.minute());
                if *seconds { (format!("{words}:{:02}", time.second()), 1) } else { (words, MINUTE) }
            }
        }
    }
}

/// A photo of the family's collection. The app fetches it for whoever looks, so nobody sees one that is not for them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Photo {
    pub id: Uuid,
    /// Shows all of it, instead of filling the box with it.
    #[serde(default)]
    pub whole: bool,
}

/// Lines and shapes. They are named and measured like those of SVG, and there is nothing among them that could run or
/// fetch something.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Drawing {
    /// What is to be seen of it: from the left, from the top, the width and the height.
    pub view: [f32; 4],
    /// Goes to all edges of its box, and does not keep its shape.
    #[serde(skip_serializing_if = "is_plain")]
    pub stretch: bool,
    /// What counts for all shapes that say nothing else, such as `fill`.
    pub all: BTreeMap<String, String>,
    pub shapes: Vec<Shape>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shape {
    /// Such as `circle`.
    pub kind: String,
    /// Such as `r`. Colors are written like an [`Ink`], and a number can be [`During`] a while.
    pub with: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "is_plain")]
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live: Option<LiveText>,
    #[serde(skip_serializing_if = "is_plain")]
    pub inside: Vec<Shape>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub press: Option<Act>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
}

/// Where a box is and how large.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    #[serde(skip_serializing_if = "is_plain")]
    pub order: Order,
    #[serde(skip_serializing_if = "is_plain")]
    pub wrap: bool,
    /// Across the direction in which things follow each other. They fill it if nothing is said.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub items: Option<Align>,
    /// In that direction.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub justify: Option<Align>,
    /// What it does itself, instead of what the box around it says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub own: Option<Align>,
    /// Between columns and between rows.
    #[serde(skip_serializing_if = "is_plain")]
    pub gap: [f32; 2],
    /// Top, right, bottom and left. The same everywhere below.
    #[serde(skip_serializing_if = "is_plain")]
    pub padding: [f32; 4],
    #[serde(skip_serializing_if = "is_plain")]
    pub margin: [Option<Length>; 4],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<Length>,
    /// Width and height.
    #[serde(skip_serializing_if = "is_plain")]
    pub least: [Option<Length>; 2],
    #[serde(skip_serializing_if = "is_plain")]
    pub most: [Option<Length>; 2],
    /// Its width divided by its height.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ratio: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grow: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shrink: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub basis: Option<Length>,
    /// Lies on the box around it, at [`Self::inset`] from its edges, and takes no room from anything else.
    #[serde(skip_serializing_if = "is_plain")]
    pub floats: bool,
    #[serde(skip_serializing_if = "is_plain")]
    pub inset: [Option<Length>; 4],
    /// How many columns and rows of a grid it takes.
    #[serde(skip_serializing_if = "is_plain")]
    pub span: [u16; 2],
    /// Cuts off what goes over its edges.
    #[serde(skip_serializing_if = "is_plain")]
    pub cuts: bool,
    /// What is wider than it can be scrolled.
    #[serde(skip_serializing_if = "is_plain")]
    pub scrolls: bool,
}

/// How the things in a box follow each other.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    #[default]
    Down,
    Up,
    Right,
    Left,
    /// In this many columns.
    Grid(u16),
    /// In as many columns as fit, each at least this wide.
    Fit(f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    Start,
    Center,
    End,
    Stretch,
    /// Words of different sizes stand on the same line.
    Baseline,
    Between,
    Around,
    Evenly,
}

/// How a box is painted.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Paint {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub back: Option<Fill>,
    /// Of the words in it, and of icons and lines that have none of their own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Ink>,
    #[serde(skip_serializing_if = "is_plain")]
    pub border: [f32; 4],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border_color: Option<Ink>,
    #[serde(skip_serializing_if = "is_plain")]
    pub dashed: bool,
    /// Top left, top right, bottom right and bottom left.
    #[serde(skip_serializing_if = "is_plain")]
    pub radius: [f32; 4],
    #[serde(skip_serializing_if = "is_plain")]
    pub shadows: Vec<Shadow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opacity: Option<Amount>,
    /// Is only a glow in its color, this soft.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blur: Option<f32>,
    /// How far to the right and down it is from where it would be.
    #[serde(skip_serializing_if = "is_plain")]
    pub moved: [f32; 2],
    #[serde(skip_serializing_if = "is_plain")]
    pub underline: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fill {
    Plain(Ink),
    /// From one color to the next, along a line with this angle in degrees. 0 goes up, and 90 to the right.
    Line {
        angle: f32,
        stops: Vec<Stop>,
    },
    /// From the middle, which is this far from the left and from the top, to the farthest corner.
    Round {
        at: [f32; 2],
        stops: Vec<Stop>,
    },
    /// Around the middle, beginning at this angle.
    Around {
        angle: f32,
        stops: Vec<Stop>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Stop {
    pub ink: Ink,
    /// From 0 to 1.
    pub at: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Shadow {
    /// To the right and down.
    pub offset: [f32; 2],
    pub blur: f32,
    pub spread: f32,
    /// The shadow of the theme if there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ink: Option<Ink>,
    #[serde(default, skip_serializing_if = "is_plain")]
    pub inside: bool,
}

/// How words look. Boxes hand it on to what is in them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Type {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<f32>,
    /// How high a line is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mono: Option<bool>,
    /// All digits are equally wide, so that a number that changes stays where it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub even: Option<bool>,
    /// Start, center or end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align: Option<Align>,
    /// Ends with three dots after this many lines.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines: Option<u16>,
    /// Stays in one line.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub whole: Option<bool>,
}

/// Something that moves all the time, for what is going on right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Moves {
    /// Only icons and drawings can.
    Spin,
    Pulse,
    Bounce,
}

/// A number that may change by itself while time goes by.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Amount {
    Always(f32),
    During(During),
}

/// Goes from one number to another between two moments, for example while an oven is on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct During {
    /// In milliseconds since 1970, like `until`.
    pub from: i64,
    pub until: i64,
    pub first: f32,
    pub last: f32,
}

impl During {
    pub fn at(&self, now: Timestamp) -> f32 {
        let whole = (self.until - self.from).max(1) as f64;
        let share = ((now.as_millisecond() - self.from) as f64 / whole).clamp(0., 1.);
        // Hands of a clock turn many thousand degrees, and a small number cannot hold those exactly.
        (self.first as f64 + (self.last as f64 - self.first as f64) * share) as f32
    }

    pub fn is_over(&self, now: Timestamp) -> bool {
        now.as_millisecond() >= self.until
    }

    /// In how many milliseconds it is `step` away from what it is now, so that an app draws it no more often than anybody
    /// can see.
    pub fn changes(&self, now: Timestamp, step: f32) -> u64 {
        let (now, change) = (now.as_millisecond(), (self.last as f64 - self.first as f64).abs());
        if now >= self.until || change == 0. {
            return u64::MAX;
        }
        let every = (self.until - self.from).max(1) as f64 * step as f64 / change;
        (self.from - now).max(0) as u64 + every.max(1.) as u64
    }
}

impl Amount {
    pub fn at(&self, now: Timestamp) -> f32 {
        match self {
            Self::Always(number) => *number,
            Self::During(during) => during.at(now),
        }
    }

    /// See [`During::changes`].
    pub fn changes(&self, now: Timestamp, step: f32) -> u64 {
        match self {
            Self::Always(_) => u64::MAX,
            Self::During(during) => during.changes(now, step),
        }
    }
}

impl fmt::Display for During {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "during({},{},{},{})", self.from, self.until, self.first, self.last)
    }
}

impl FromStr for During {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        let inside = text.trim().strip_prefix("during(").and_then(|rest| rest.strip_suffix(')')).ok_or(())?;
        let parts: Vec<_> = inside.split(',').map(str::trim).collect();
        let [from, until, first, last] = parts[..] else { return Err(()) };
        let moment = |text: &str| text.parse::<i64>().map_err(drop);
        let number = |text: &str| text.parse::<f32>().ok().filter(|number| number.is_finite()).ok_or(());
        Ok(Self { from: moment(from)?, until: moment(until)?, first: number(first)?, last: number(last)? })
    }
}

/// The text with every [`During`] in it as the number it is right now, and in how many milliseconds one of them looks
/// different.
pub fn right_now(text: &str, now: Timestamp) -> (String, u64) {
    const STEP: f32 = 0.2;
    let (mut told, mut rest, mut changes) = (String::new(), text, u64::MAX);
    while let Some(start) = rest.find("during(") {
        let Some(end) = rest[start..].find(')') else { break };
        let whole = &rest[start..=start + end];
        told.push_str(&rest[..start]);
        match whole.parse::<During>() {
            Ok(during) => {
                changes = changes.min(during.changes(now, STEP));
                told.push_str(&during.at(now).to_string());
            }
            Err(()) => told.push('0'),
        }
        rest = &rest[start + end + 1..];
    }
    told.push_str(rest);
    (told, changes)
}

impl fmt::Display for Amount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Always(number) => number.fmt(f),
            Self::During(during) => during.fmt(f),
        }
    }
}

impl FromStr for Amount {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        if let Ok(during) = text.parse() {
            return Ok(Self::During(during));
        }
        text.trim().parse().ok().filter(|number: &f32| number.is_finite()).map(Self::Always).ok_or(())
    }
}

/// `auto`, points such as `12`, or a share of the box around it such as `50%`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Length {
    Auto,
    Points(Amount),
    /// 1 is all of it.
    Share(Amount),
}

impl fmt::Display for Length {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let hundred = |amount: &Amount| match *amount {
            Amount::Always(number) => Amount::Always(number * 100.),
            Amount::During(d) => Amount::During(During { first: d.first * 100., last: d.last * 100., ..d }),
        };
        match self {
            Self::Auto => f.write_str("auto"),
            Self::Points(amount) => amount.fmt(f),
            Self::Share(amount) => write!(f, "{}%", hundred(amount)),
        }
    }
}

impl FromStr for Length {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        match text.trim() {
            "auto" => Ok(Self::Auto),
            text => match text.strip_suffix('%') {
                Some(share) => Ok(Self::Share(match share.parse()? {
                    Amount::Always(number) => Amount::Always(number / 100.),
                    Amount::During(d) => Amount::During(During { first: d.first / 100., last: d.last / 100., ..d }),
                })),
                None => text.parse().map(Self::Points),
            },
        }
    }
}

/// A color that knows what it is for, such as `text`, `accent` or `emerald-500`, so that each app can make it fit its theme
/// and whether it is light or dark. `#ff8800` is always the same, for the color that something really has.
/// `accent/20` is hardly there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ink {
    pub tone: Tone,
    /// From 0 to 1.
    pub opacity: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Role(Role),
    /// From 50, which is almost white, to 950, which is almost black.
    Hue(Hue, u16),
    Exact(u32),
    White,
    Black,
    /// The color of the words around it.
    Same,
}

macro_rules! named {
    ($(#[$about:meta])* $name:ident { $($(#[$more:meta])* $one:ident $word:literal),* $(,)? }) => {
        $(#[$about])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name { $($(#[$more])* $one),* }

        impl $name {
            pub const ALL: &[Self] = &[$(Self::$one),*];

            pub fn name(self) -> &'static str {
                match self { $(Self::$one => $word),* }
            }

            pub fn called(name: &str) -> Option<Self> {
                match name { $($word => Some(Self::$one),)* _ => None }
            }
        }
    };
}

named! {
    /// What a color of the theme is for.
    Role {
        Text "text",
        /// Words that matter less.
        Quiet "quiet",
        Faint "faint",
        Accent "accent",
        /// Words on the accent.
        OnAccent "on-accent",
        /// The accent where it has to be read.
        AccentText "accent-text",
        /// A breath of the accent.
        Selected "selected",
        /// The page behind everything.
        Page "page",
        Card "card",
        /// A little apart from what is behind it.
        Subtle "subtle",
        /// The same, but more, such as the empty part of a bar.
        Track "track",
        Line "line",
        Critical "critical",
    }
}

named! {
    Hue {
        Red "red", Orange "orange", Amber "amber", Yellow "yellow", Lime "lime", Green "green", Emerald "emerald",
        Teal "teal", Cyan "cyan", Sky "sky", Blue "blue", Indigo "indigo", Violet "violet", Purple "purple",
        Fuchsia "fuchsia", Pink "pink", Rose "rose", Gray "gray",
    }
}

impl Ink {
    pub const fn role(role: Role) -> Self {
        Self { tone: Tone::Role(role), opacity: 1. }
    }

    pub const fn hue(hue: Hue, shade: u16) -> Self {
        Self { tone: Tone::Hue(hue, shade), opacity: 1. }
    }
}

impl fmt::Display for Ink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.tone {
            Tone::Role(role) => f.write_str(role.name())?,
            Tone::Hue(hue, shade) => write!(f, "{}-{shade}", hue.name())?,
            Tone::Exact(color) => write!(f, "#{color:06x}")?,
            Tone::White => f.write_str("white")?,
            Tone::Black => f.write_str("black")?,
            Tone::Same => f.write_str("same")?,
        }
        if self.opacity < 1. { write!(f, "/{}", (self.opacity * 1000.).round() / 10.) } else { Ok(()) }
    }
}

impl FromStr for Ink {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        let (name, opacity) = match text.trim().split_once('/') {
            Some((name, percent)) => (name, percent.parse::<f32>().map_err(drop)? / 100.),
            None => (text.trim(), 1.),
        };
        let tone = match name {
            "white" => Tone::White,
            "black" => Tone::Black,
            "same" => Tone::Same,
            _ if name.starts_with('#') && name.len() == 7 => {
                Tone::Exact(u32::from_str_radix(&name[1..], 16).map_err(drop)?)
            }
            _ => match (Role::called(name), name.rsplit_once('-')) {
                (Some(role), _) => Tone::Role(role),
                (None, Some((hue, shade))) => Tone::Hue(Hue::called(hue).ok_or(())?, shade.parse().map_err(drop)?),
                _ => return Err(()),
            },
        };
        Ok(Self { tone, opacity: opacity.clamp(0., 1.) })
    }
}

/// Written as one word. What a newer hub says is not a reason to show nothing at all.
macro_rules! in_words {
    ($name:ident, $other:expr) => {
        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
                to.collect_str(self)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
                Ok(String::deserialize(from)?.parse().unwrap_or($other))
            }
        }
    };
}

in_words!(Ink, Ink { tone: Tone::Same, opacity: 1. });
in_words!(Length, Length::Auto);
in_words!(Amount, Amount::Always(1.));

impl Node {
    /// Itself and everything in it.
    pub fn each(&self, see: &mut impl FnMut(&Node)) {
        see(self);
        self.inside.iter().for_each(|node| node.each(see));
    }

    /// Whether it is only a box, which can still have a color.
    pub fn is_empty(&self) -> bool {
        self.inside.is_empty()
            && self.words.is_empty()
            && self.icon.is_none()
            && self.photo.is_none()
            && self.drawing.is_none()
            && self.part.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(second: i64) -> Timestamp {
        Timestamp::from_second(second).unwrap()
    }

    #[test]
    fn colors_and_lengths_are_words() {
        for ink in ["text", "accent/20", "on-accent", "accent-text", "emerald-500", "#ff8800/12.5", "white/10", "same"]
        {
            assert_eq!(ink.parse::<Ink>().unwrap().to_string(), ink);
        }
        for wrong in ["", "blurple-500", "#ff88", "accent/x", "emerald"] {
            assert!(wrong.parse::<Ink>().is_err(), "{wrong}");
        }
        for length in ["auto", "12", "-4.5", "50%", "during(0,1000,0,100)%", "during(0,1000,3,4)"] {
            assert_eq!(length.parse::<Length>().unwrap().to_string(), length);
        }
        assert!("NaN".parse::<Length>().is_err() && "during(1,2,3)".parse::<Amount>().is_err());
    }

    #[test]
    fn numbers_move_with_the_time() {
        let oven: Amount = "during(10000,20000,100,0)".parse().unwrap();
        assert_eq!((oven.at(at(5)), oven.at(at(15)), oven.at(at(99))), (100., 50., 0.));
        assert_eq!((oven.changes(at(15), 1.), oven.changes(at(20), 1.)), (100, u64::MAX));
        assert_eq!(oven.changes(at(7), 1.), 3100, "nothing moves before it begins");
        let turned = right_now("rotate(during(10000,20000,0,100) 50 50)", at(15));
        assert_eq!(turned, ("rotate(50 50 50)".into(), 20));
        assert_eq!(right_now("during(broken", at(15)).0, "during(broken");
    }

    #[test]
    fn words_about_the_time_stay_right() {
        let until = |seconds: i64, part| LiveText::Until { at: at(seconds), part }.now(at(0)).0.replace('\u{a0}', " ");
        assert_eq!(until(3 * 86400, None), "3 days");
        assert_eq!(until(86400 + 2 * 3600, None), "1 day 2 h");
        assert_eq!(until(2 * 3600 + 65, None), "2:01:05");
        assert_eq!((until(65, None), until(-5, None)), ("01:05".into(), "00:00".into()));
        assert_eq!(until(86400 + 65, Some(TimePart::Minutes)), "01");
        let rough = |seconds: i64| until(seconds, Some(TimePart::Rough));
        assert_eq!([rough(20), rough(298), rough(7500), rough(7200)], ["now", "4 min", "2 h 5 min", "2 h"]);
        assert_eq!(LiveText::Since(at(0)).now(at(3 * 3600 + 60)), ("3 hours ago".into(), 59 * 60 * 1000));
        let clock = LiveText::Clock { zone: "Asia/Tokyo".into(), seconds: false };
        assert_eq!(clock.now(at(0)), ("09:00".into(), 60_000));
    }

    #[test]
    fn words_about_the_time_are_written_again_when_they_change() {
        let half = |millis: i64| Timestamp::from_millisecond(millis).unwrap();
        for part in [None, Some(TimePart::Rough), Some(TimePart::Days), Some(TimePart::Hours), Some(TimePart::Seconds)]
        {
            for left in [400, 1000, 59_500, 60_000, 61_200, 3_600_000, 86_400_000, 90_000_300, 172_800_000, 300_000_000]
            {
                let live = LiveText::Until { at: half(left), part };
                let (words, changes) = live.now(half(0));
                let later = |millis: i64| live.now(half(millis)).0;
                if changes == u64::MAX {
                    assert_eq!(later(left), words, "{part:?} {left}");
                    continue;
                }
                assert_eq!(later(changes as i64 - 1), words, "{part:?} {left}");
                assert_ne!(later(changes as i64), words, "{part:?} {left}");
            }
        }
        let until = |seconds: i64| LiveText::Until { at: at(seconds), part: None };
        assert!(until(4000).ticks(at(0)) && !until(100_000).ticks(at(0)));
    }

    #[test]
    fn a_design_is_small_and_an_unknown_kind_is_only_empty() {
        let node = Node { words: vec![Span { text: "Hi".into(), ..Span::default() }], ..Node::default() };
        assert_eq!(serde_json::to_string(&node).unwrap(), r#"{"words":[{"text":"Hi"}]}"#);
        let newer = r#"{"hologram":{"of":"a cat"},"paint":{"color":"glitter"}}"#;
        let node: Node = serde_json::from_str(newer).unwrap();
        assert!(node.is_empty() && node.paint.color.unwrap().tone == Tone::Same);
    }
}
