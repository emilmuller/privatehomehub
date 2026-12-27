use jiff::{
    Timestamp,
    civil::{Date, DateTime, Weekday},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::{
    Audience,
    accounts::Service,
    attachments::{Attachable, ChangeAttachments},
    homes::Access,
    sky::SkyScene,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Calendar {
    pub id: Uuid,
    pub audience: Audience,
    /// Goes up with every change, so that two people do not overwrite each other.
    pub version: i64,
    #[serde(flatten)]
    pub details: CalendarDetails,
    /// Set if another part of the hub fills it and takes something new from here, such as a task for a day. Send it back
    /// with [`TouchProvided`], a title and the day.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_add: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarDetails {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Such as `#0088FF`, best one of [`COLORS`](crate::colors::COLORS). Apps adjust it to their light and dark looks.
    pub color: String,
    /// One emoji, such as `⚽`, that stands for its events.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Whose time its events take when they do not name anybody, such as Alice in `Alice's work`. Nobody is needed
    /// here for a private calendar: that is always about whoever has it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub people: Vec<Uuid>,
    #[serde(default)]
    pub content: CalendarContent,
}

/// Where the events of a calendar come from.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CalendarContent {
    /// People and the AI put them there.
    #[default]
    Events,
    /// Somebody else keeps them, in a calendar file on the internet such as `https://example.com/school.ics`.
    Followed { address: String },
    /// It is in an account that somebody has at another service, such as `iCloud`. Changes go both ways, unless the
    /// service only lets the hub look.
    Connected { service: String, can_write: bool },
    /// Another home shares it with this one. It belongs to them, and only the hub makes one. `name` is what they call the
    /// calendar.
    Shared { home: Uuid, name: String, access: Access },
    /// A virtual calendar: everything in some other calendars, which can be virtual themselves.
    Combined { calendars: Vec<Uuid> },
    /// Moon phases, feasts and other days of the catalogue, by their ids.
    SpecialDays { days: Vec<String> },
    /// The public holidays of a country, such as `DK`, and optionally of one of its regions, such as `BY` in `DE`.
    /// Without a country, of the one the home is in, once the hub knows that.
    Holidays {
        #[serde(default)]
        country: Option<String>,
        #[serde(default)]
        region: Option<String>,
        /// One of [`Country::more`] instead of the public holidays, such as `flag-days`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
    },
    /// A live view on other things the hub knows, such as birthdays. Named after the database view behind it, which
    /// the AI can create.
    Live { view: String },
    /// Another part of the hub or a plugin fills it, such as `weather`. `options` are what somebody chose from
    /// [`ProviderAbout::options`], by their ids.
    Provided {
        by: String,
        #[serde(default)]
        options: Value,
    },
}

impl CalendarContent {
    /// Whether its events are stored, and not worked out when somebody looks.
    pub fn has_events(&self) -> bool {
        matches!(self, Self::Events | Self::Followed { .. } | Self::Connected { .. } | Self::Shared { .. })
    }

    /// Whether people can put events into it and change the ones in there.
    pub fn can_change(&self) -> bool {
        matches!(
            self,
            Self::Events | Self::Connected { can_write: true, .. } | Self::Shared { access: Access::Edit, .. }
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewCalendar {
    #[serde(default)]
    pub audience: Audience,
    #[serde(flatten)]
    pub details: CalendarDetails,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditCalendar {
    /// The version the change was made to.
    pub version: i64,
    #[serde(flatten)]
    pub details: CalendarDetails,
}

/// Shows a calendar to the family, or keeps it to oneself again.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ShareCalendar {
    pub audience: Audience,
}

/// Something a person typed or pasted to add a calendar that is elsewhere.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FindCalendar {
    pub text: String,
}

/// What [`FindCalendar`] leads to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FoundCalendar {
    /// A calendar somebody publishes. Follow it with [`CalendarContent::Followed`].
    Link {
        address: String,
        name: String,
        events: usize,
        /// A few of the events that come next, to see that it is the right one.
        next: Vec<Occurrence>,
    },
    /// An account to sign in to.
    Account { service: Service, username: String },
}

/// The calendars in an account at another service, as they are there right now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountCalendars {
    pub calendars: Vec<OutsideCalendar>,
    /// Why nobody can say what is in there right now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutsideCalendar {
    pub address: String,
    pub name: String,
    #[serde(default)]
    pub color: String,
    pub can_write: bool,
    /// Which one it is here, once it is connected.
    #[serde(default)]
    pub calendar: Option<Uuid>,
}

/// Connects some calendars of an account.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectCalendars {
    pub audience: Audience,
    pub addresses: Vec<String>,
}

/// When something is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum When {
    /// Whole days, wherever you are. `last` is included.
    Days { first: Date, last: Date },
    /// From one time to another, as clocks show it in a time zone such as `Europe/Copenhagen`.
    Times {
        start: DateTime,
        end: DateTime,
        time_zone: String,
        /// Only if it ends in another time zone, like a flight.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end_time_zone: Option<String>,
    },
}

impl When {
    /// The start as clocks show it, which also identifies one occurrence of a repeating event.
    pub fn start(&self) -> DateTime {
        match self {
            Self::Days { first, .. } => first.to_datetime(jiff::civil::Time::midnight()),
            Self::Times { start, .. } => *start,
        }
    }

    /// The last day begins then if it is whole days.
    pub fn end(&self) -> DateTime {
        match self {
            Self::Days { last, .. } => last.to_datetime(jiff::civil::Time::midnight()),
            Self::Times { end, .. } => *end,
        }
    }
}

/// How an event repeats.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Repeat {
    /// A regular pattern as an iCalendar rule, such as `FREQ=WEEKLY;BYDAY=TU`. With `RSCALE` (RFC 7529) it follows
    /// another calendar: `RSCALE=CHINESE;FREQ=YEARLY` is a birthday in the Chinese calendar.
    Rule { rule: String },
    /// Days no regular pattern can describe, such as every full moon or two days before Easter.
    Days {
        days: DayRule,
        /// The last day it can happen on.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until: Option<Date>,
    },
}

/// How a task repeats, such as cleaning a bathroom. It is written like the repeat of an event, with one thing more.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskRepeat {
    #[serde(flatten)]
    pub repeat: Repeat,
    /// The next time is counted from the day it was done, and not from the day it was due. Of a rule, only how often
    /// counts then: every week is a week later, whatever the weekday.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub after_done: bool,
}

/// Finds days that move around: start from an anchor, then move from there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DayRule {
    pub anchor: Anchor,
    /// Applied one after another.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shifts: Vec<Shift>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Anchor {
    /// The same date every year. The 29th of February only exists in leap years.
    Date { month: i8, day: i8 },
    /// Easter Sunday.
    Easter { church: Church },
    /// A date in another calendar. `month` is a number, with an `L` for a leap month, such as `5L`. `day` counts from
    /// the end of the month if it is negative.
    Cultural { calendar: CulturalCalendar, month: String, day: i8 },
    /// A phase of the moon: every one, or only the first one on or after a date each year.
    Moon {
        phase: MoonPhase,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<MonthDay>,
        /// Whose clocks decide on which day it falls. Without one, those of whoever looks.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        time_zone: Option<String>,
    },
    /// The start of a season, as the sun has it.
    Sun {
        turn: SunTurn,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        time_zone: Option<String>,
    },
    /// When clocks are put forward or back where whoever looks is.
    ClockChange { forward: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonthDay {
    pub month: i8,
    pub day: i8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Church {
    /// Catholic and Protestant.
    Western,
    Orthodox,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CulturalCalendar {
    /// Also used in Vietnam and Singapore, with rare differences of a day in Vietnam.
    Chinese,
    Korean,
    Hebrew,
    /// Umm al-Qura, the calculated calendar of Saudi Arabia. Communities that watch the sky can be a day off.
    Islamic,
    Persian,
    /// The Indian national calendar.
    Indian,
    Ethiopian,
    Coptic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MoonPhase {
    New,
    FirstQuarter,
    Full,
    LastQuarter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SunTurn {
    MarchEquinox,
    JuneSolstice,
    SeptemberEquinox,
    DecemberSolstice,
}

/// One step away from an anchor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Shift {
    /// So many days later, or earlier if negative.
    Days { days: i32 },
    /// To the nearest such weekday in one direction. Stays if it already is one, unless `strictly`.
    Weekday {
        #[serde(with = "weekday")]
        weekday: Weekday,
        before: bool,
        #[serde(default)]
        strictly: bool,
    },
    /// So many days later or earlier, but only if it falls on that weekday.
    IfWeekday {
        #[serde(with = "weekday")]
        weekday: Weekday,
        days: i32,
    },
}

/// Weekdays as `monday` to `sunday`.
mod weekday {
    use jiff::civil::Weekday;
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    const NAMES: [&str; 7] = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];

    pub fn serialize<S: Serializer>(day: &Weekday, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(NAMES[day.to_monday_zero_offset() as usize])
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Weekday, D::Error> {
        let text = String::deserialize(deserializer)?;
        let index = NAMES.iter().position(|name| *name == text).ok_or_else(|| D::Error::custom("not a weekday"))?;
        Weekday::from_monday_zero_offset(index as i8).map_err(D::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventStatus {
    #[default]
    Confirmed,
    Tentative,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    #[default]
    Waiting,
    Yes,
    Maybe,
    No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Participant {
    pub person: Uuid,
    #[serde(default)]
    pub reply: Reply,
}

/// A contact who comes to an event. Only those who can see both get to know it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Guest {
    pub contact: Uuid,
    /// The hub fills in what they are called and who can see the contact.
    #[serde(default)]
    pub name: String,
    #[serde(default = "nobody_else")]
    pub audience: Audience,
    /// What they said about coming. Nothing if nobody has asked them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<Reply>,
    /// The person who has invited them by mail, and who gets the answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invited_by: Option<Uuid>,
}

impl Guest {
    /// Nobody has asked them yet.
    pub fn new(contact: Uuid, name: impl Into<String>, audience: Audience) -> Self {
        Self { contact, name: name.into(), audience, reply: None, invited_by: None }
    }
}

fn nobody_else() -> Audience {
    Audience::Private
}

/// Everything about an event that people can change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventDetails {
    pub calendar: Uuid,
    pub title: String,
    pub when: When,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<Repeat>,
    #[serde(default)]
    pub location: String,
    #[serde(default)]
    pub notes: String,
    /// Instead of the color of the calendar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// One emoji, instead of the icon of the calendar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Whether it takes up the time of the people in it.
    #[serde(default = "yes")]
    pub busy: bool,
    #[serde(default)]
    pub status: EventStatus,
    /// Minutes before the start. Whole days start at midnight, so -540 means at nine that morning.
    #[serde(default)]
    pub reminders: Vec<i32>,
    #[serde(default)]
    pub people: Vec<Participant>,
    /// Contacts who come as well, out of those that whoever asks can see. Without a list, whoever is there already stays,
    /// and so does everybody whom they cannot see.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guests: Option<Vec<Guest>>,
    /// The chat in which people have a video meeting about it. Whoever is not in that chat needs its meeting link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meeting: Option<Uuid>,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub id: Uuid,
    pub version: i64,
    /// Set if this is one occurrence of a repeating event that was changed on its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub series: Option<SeriesPart>,
    /// The person who made it, if it was one with an account.
    pub created_by: Option<Uuid>,
    pub updated_at: Timestamp,
    /// How it repeats, in words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeats: Option<String>,
    #[serde(flatten)]
    pub details: EventDetails,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeriesPart {
    /// The repeating event.
    pub event: Uuid,
    /// When this occurrence would have started.
    pub original: DateTime,
}

/// Which occurrences of a repeating event a change is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    This,
    ThisAndLater,
    #[default]
    All,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditEvent {
    pub version: i64,
    #[serde(default)]
    pub scope: Scope,
    /// The occurrence that was edited, as in [`Occurrence::original`]. `details.when` is then about this occurrence,
    /// also if the change is for all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original: Option<DateTime>,
    /// A name the app makes up for this change. With it, the change can be taken back for some minutes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo: Option<Uuid>,
    pub details: EventDetails,
    /// Belongs to the same change, and to the same occurrences.
    #[serde(default, skip_serializing_if = "ChangeAttachments::is_empty")]
    pub attachments: ChangeAttachments,
}

/// An event to add, with what is attached to it from the start.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewEvent {
    #[serde(flatten)]
    pub details: EventDetails,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachable>,
}

impl From<EventDetails> for NewEvent {
    fn from(details: EventDetails) -> Self {
        Self { details, attachments: Vec::new() }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DeleteEvent {
    #[serde(default)]
    pub scope: Scope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original: Option<DateTime>,
    /// A name the app makes up for this change. With it, the change can be taken back for some minutes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo: Option<Uuid>,
}

/// Something to draw on the calendar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Occurrence {
    /// The calendar it is really in, also when it was reached through a combined one.
    pub calendar: Uuid,
    /// What to open: the event, or for live calendars the thing itself. None for holidays and special days.
    pub event: Option<Uuid>,
    /// Who can see it, if these are fewer than those who can see its calendar. The birthday of a contact that only one
    /// person knows is in the calendar with all the others, for that person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audience: Option<Audience>,
    /// Which occurrence of a repeating event this is. Send it along to change only this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original: Option<DateTime>,
    pub title: String,
    pub when: When,
    /// The same as moments, in the time zone that was asked for, so that apps can sort and place it.
    pub starts_at: Timestamp,
    pub ends_at: Timestamp,
    /// The exact moment, for a moon phase or an equinox.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moment: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub location: String,
    /// More about something that nobody can open. Events have their notes in [`Event`].
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// Where to look, for something in the sky.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sky: Option<Box<SkyScene>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// One emoji, instead of the icon of the calendar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Look::is_event")]
    pub look: Look,
    /// What ticking it off does, or taking the tick away. Send it back with [`TouchProvided`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<Value>,
    /// What moving it to another day does. Send it back with [`TouchProvided`] and the new day.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_move: Option<Value>,
    pub busy: bool,
    pub status: EventStatus,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub people: Vec<Participant>,
    /// See [`EventDetails::guests`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guests: Vec<Guest>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reminders: Vec<i32>,
    /// See [`EventDetails::meeting`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meeting: Option<Uuid>,
}

impl Occurrence {
    /// Whose time it takes, for `me` who looks at it. These are the people in it who did not say no. When it does not
    /// name anybody, its calendar tells: a private one is about whoever has it. Nobody, when it does not say.
    pub fn whose(&self, calendar: Option<&Calendar>, me: Uuid) -> Vec<Uuid> {
        if !self.people.is_empty() {
            return self.people.iter().filter(|who| who.reply != Reply::No).map(|who| who.person).collect();
        }
        match calendar {
            Some(calendar) if !calendar.details.people.is_empty() => calendar.details.people.clone(),
            Some(calendar) if calendar.audience == Audience::Private && self.look.is_happening() => vec![me],
            _ => vec![],
        }
    }

    /// Who can see it. In a calendar for everyone at home there can be something that only one of them knows, see
    /// [`Self::audience`]. Without the calendar it counts as private.
    pub fn seen_by(&self, calendar: Option<&Calendar>) -> Audience {
        self.audience.or(calendar.map(|calendar| calendar.audience)).unwrap_or(Audience::Private)
    }
}

/// Ticks off, moves or adds something in a calendar that another part of the hub fills. That part does it, so it is one
/// and the same thing wherever people see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TouchProvided {
    /// [`Occurrence::check`], [`Occurrence::to_move`] or [`Calendar::to_add`].
    pub with: Value,
    /// What something new is called.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Where it was moved to, or where something new goes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<When>,
    /// How something new repeats.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<Repeat>,
    /// Where whoever does it is.
    pub time_zone: String,
}

/// How to draw something on the calendar.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Look {
    /// A small mark next to the date, with its icon and its title, such as the weather.
    Mark,
    /// Photos of a day, the best one first. `count` is how many there are in all: who asks for a single day gets them, and
    /// for more days only a few of each.
    Photos { photos: Vec<crate::WallPhoto>, count: u32 },
    /// Something to do, with a box to tick, such as a chore. It is smaller than an event, so that it does not crowd them.
    Task { done: bool },
    /// With its name and time, like everything people add. Also for what an app does not know yet.
    #[default]
    #[serde(other)]
    Event,
}

impl Look {
    pub fn is_event(&self) -> bool {
        *self == Self::Event
    }

    /// Something that people do, and not only something to know about the day, such as the weather.
    pub fn is_happening(&self) -> bool {
        matches!(self, Self::Event | Self::Task { .. })
    }
}

/// A part of the hub that can fill a calendar, and what there is to choose about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderAbout {
    /// For [`CalendarContent::Provided`].
    pub id: String,
    /// Also the first name of a calendar with it.
    pub name: String,
    /// A few words, such as `The forecast for where you live`.
    pub about: String,
    /// One emoji, which a calendar with it begins with.
    pub icon: String,
    #[serde(default)]
    pub options: Vec<ProviderOption>,
    /// Set if a calendar with it appears by itself, for the family or for one person. Nobody has to add it, and it stays
    /// away once somebody deletes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offer: Option<Audience>,
    /// See [`Calendar::to_add`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_add: Option<Value>,
}

/// Something people can choose. Apps draw it by its kind, so that nobody has to write a form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderOption {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub about: String,
    #[serde(flatten)]
    pub kind: OptionKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum OptionKind {
    /// Stored as true or false.
    Switch { default: bool },
    /// One of some, stored as its id. Without a choice it is `any`, such as `Everybody`.
    Choice { any: String, choices: Vec<OptionChoice> },
    /// Somewhere on Earth that people search for, stored as a [`Location`](crate::Location). Without a choice it is
    /// `any`, such as `Home`.
    Place { any: String },
    /// A date, stored such as `2026-12-23`. Without a choice there is none.
    Day,
    /// From a newer hub.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OptionChoice {
    pub id: String,
    pub name: String,
}

/// What to show between two days.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgendaRequest {
    pub from: Date,
    /// Not included.
    pub to: Date,
    /// Where whoever looks is, such as `Europe/Copenhagen`.
    pub time_zone: String,
    /// All calendars if empty.
    #[serde(default)]
    pub calendars: Vec<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Agenda {
    /// In the order they start, longer ones first.
    pub occurrences: Vec<Occurrence>,
    /// Calendars that could not be read, and why. The others are complete.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<CalendarProblem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarProblem {
    pub calendar: Uuid,
    pub reason: String,
}

/// Something typed in plain English, such as `Lunch with Anna on Friday at 1`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReadText {
    pub text: String,
    /// What the clock shows where it was typed.
    pub now: DateTime,
    pub time_zone: String,
    /// Whether clocks there count to 24, so that 7:45 is always in the morning.
    #[serde(default)]
    pub clock_24: bool,
}

/// An event as it was understood, to be checked before it is saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventDraft {
    pub title: String,
    pub when: When,
    pub repeat: Option<Repeat>,
    /// How it repeats, in words.
    pub repeats: Option<String>,
    pub location: String,
    /// People of the family who were mentioned.
    pub people: Vec<Uuid>,
    /// And contacts, if the text says that something is with them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guests: Vec<Guest>,
    /// Where events like this one went before, if that is clear.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calendar: Option<Uuid>,
    /// Which part of the text was read as what, to highlight while typing.
    pub words: Vec<TextPart>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextPart {
    /// Bytes from the start of the text.
    pub start: usize,
    pub end: usize,
    pub meaning: Meaning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Meaning {
    Title,
    Person,
    When,
    Repeat,
    Place,
}

/// A day in the catalogue: a feast, a moon phase, the start of summer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecialDay {
    /// Such as `easter-sunday`.
    pub id: String,
    pub name: String,
    /// What it belongs to, such as `Jewish` or `Moon and sun`.
    pub tradition: String,
    /// One sentence for those who do not know it.
    pub about: String,
    /// One emoji that people know it by, if there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub rule: DayRule,
    /// How many days it lasts.
    pub days: u8,
    /// It really begins at sunset the evening before.
    #[serde(default)]
    pub from_evening_before: bool,
    /// Depends on local sightings or customs, so it can be a day off.
    #[serde(default)]
    pub approximate: bool,
    /// The next times it starts.
    pub next: Vec<Date>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Country {
    /// Such as `DK`.
    pub code: String,
    pub name: String,
    /// The ones with holidays of their own.
    pub regions: Vec<Region>,
    /// What else there is for this country, such as its flag days.
    #[serde(default)]
    pub more: Vec<ReadyMade>,
}

/// A part of a country, such as `RJ` for Rajasthan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Region {
    pub code: String,
    pub name: String,
    /// What there is only here.
    #[serde(default)]
    pub more: Vec<ReadyMade>,
}

/// A calendar that somebody only has to switch on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadyMade {
    /// For [`CalendarContent::Holidays`], such as `flag-days`.
    pub id: String,
    pub name: String,
    pub about: String,
    pub icon: String,
}

/// What is in a calendar file, for somebody who decides whether they want it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarFile {
    /// What it calls itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// How many there are.
    pub count: usize,
    /// The first ones of them. They are in no calendar yet.
    pub events: Vec<EventDetails>,
    /// How many could not be read.
    #[serde(default)]
    pub skipped: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Imported {
    /// Where they are now. `None` if there was nothing to import.
    pub calendar: Option<Uuid>,
    /// How many the file has.
    pub events: usize,
    /// How many of them were never here before.
    pub new: usize,
    /// Entries that could not be read, and why.
    pub skipped: Vec<String>,
}
