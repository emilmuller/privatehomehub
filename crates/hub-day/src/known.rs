//! Everything there is to know about the days ahead of one person, collected once and then only looked at.

use std::collections::{HashMap, HashSet};

use hub_notice::Asked;
use hub_protocol::{
    Audience,
    calendar::{Calendar, EventStatus, Occurrence, When},
    notices::{Thing, ThingKind},
    weather::Forecast,
};
use jiff::{Timestamp, ToSpan, civil::Date};
use uuid::Uuid;

use crate::nature::Nature;

/// Younger than this, somebody has to be taken where they are going, unless the family says something else.
const LITTLE: i32 = 12;
const GROWN_UP: i32 = 18;
/// From this age on they may stay at home for some days while everyone else is away.
const ALONE: i32 = 16;

pub struct Known {
    pub asked: Asked,
    pub people: Vec<Somebody>,
    /// What people do, in the order it starts. Only what the one who asks can see.
    pub plans: Vec<Plan>,
    /// Feasts and birthdays.
    pub marks: Vec<Mark>,
    /// Around home. None when nobody wants to know, or nobody can say.
    pub weather: Option<Forecast>,
    /// Who asks whoever looks to an event, by the event.
    pub invited_by: HashMap<Uuid, Uuid>,
    pub has_ai: bool,
}

pub struct Somebody {
    pub id: Uuid,
    pub name: String,
    pub has_account: bool,
    pub birthday: Option<Date>,
    /// Who looks after them, where somebody said so.
    pub carers: Vec<Uuid>,
}

impl Somebody {
    pub fn first_name(&self) -> &str {
        self.name.split_whitespace().next().unwrap_or(&self.name)
    }

    fn age(&self, today: Date) -> Option<i32> {
        let birthday = self.birthday?;
        let had_it = (today.month(), today.day()) >= (birthday.month(), birthday.day());
        Some(i32::from(today.year()) - i32::from(birthday.year()) - i32::from(!had_it))
    }
}

/// A day that is something special.
pub struct Mark {
    pub title: String,
    pub day: Date,
    /// Whose birthday it is.
    pub person: Option<Uuid>,
}

/// Something that somebody does.
#[derive(Debug, Clone)]
pub struct Plan {
    pub it: Occurrence,
    /// Whose time it takes. Nobody, if it does not say.
    pub who: Vec<Uuid>,
    pub nature: Nature,
    /// Whoever can see it.
    pub audience: Audience,
}

/// From one moment to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: Timestamp,
    pub end: Timestamp,
}

impl Span {
    /// So many minutes before a moment and after it.
    pub fn around(moment: Timestamp, before: i64, after: i64) -> Self {
        let add = |minutes: i64| moment.saturating_add(minutes.minutes()).unwrap_or(moment);
        Self { start: add(-before), end: add(after) }
    }

    pub fn minutes(self) -> i64 {
        self.end.duration_since(self.start).as_mins()
    }

    /// How many minutes both last.
    pub fn shares(self, other: Self) -> i64 {
        Self { start: self.start.max(other.start), end: self.end.min(other.end) }.minutes().max(0)
    }

    pub fn contains(self, other: Self) -> bool {
        self.start <= other.start && other.end <= self.end
    }
}

impl Plan {
    pub fn new(it: Occurrence, calendar: Option<&Calendar>, me: Uuid, nature: Nature) -> Self {
        let audience = calendar.map_or(Audience::Home, |calendar| calendar.audience);
        Self { who: it.whose(calendar, me), audience, nature, it }
    }

    /// Not everybody at home can see it.
    pub fn is_private(&self) -> bool {
        self.audience != Audience::Home
    }

    /// Who can see it. In a calendar for everyone at home there can be something that only one of them knows.
    pub fn seen_by(&self) -> Audience {
        self.it.audience.unwrap_or(self.audience)
    }

    pub fn is_timed(&self) -> bool {
        matches!(self.it.when, When::Times { .. })
    }

    pub fn span(&self) -> Span {
        Span { start: self.it.starts_at, end: self.it.ends_at }
    }

    /// Whether those in it cannot be somewhere else meanwhile. Something for whole days only does that when they are
    /// away: a deadline takes nobody's time.
    pub fn takes_time(&self) -> bool {
        self.it.busy && self.it.status != EventStatus::Cancelled && (self.is_timed() || self.nature.away)
    }

    pub fn repeats(&self) -> bool {
        self.it.original.is_some()
    }

    /// The day it starts on, as its own clocks show it.
    pub fn day(&self) -> Date {
        self.it.when.start().date()
    }

    /// A name for this one time it happens.
    pub fn name(&self) -> String {
        let event = self.it.event.map(|event| event.to_string()).unwrap_or_default();
        format!("{event}@{}", self.day())
    }

    pub fn thing(&self) -> Option<Thing> {
        self.it.event.map(|_| Thing::new(ThingKind::Event, self.name()))
    }
}

impl Known {
    pub fn me(&self) -> Uuid {
        self.asked.person
    }

    pub fn person(&self, id: Uuid) -> Option<&Somebody> {
        self.people.iter().find(|person| person.id == id)
    }

    pub fn first_name(&self, id: Uuid) -> &str {
        self.person(id).map_or("Someone", Somebody::first_name)
    }

    pub fn is_grown_up(&self, person: &Somebody) -> bool {
        let is_child = !person.has_account || !person.carers.is_empty();
        !is_child && person.age(self.asked.today()).is_none_or(|age| age >= GROWN_UP)
    }

    /// Those who are not grown up yet, also if they have an account.
    pub fn children(&self) -> impl Iterator<Item = &Somebody> {
        let is_child = |person: &&Somebody| match person.age(self.asked.today()) {
            Some(age) => age < GROWN_UP,
            None => !person.has_account || !person.carers.is_empty(),
        };
        self.people.iter().filter(is_child)
    }

    /// The children who are not at home either when no grown-up is.
    pub fn come_along(&self) -> impl Iterator<Item = &Somebody> {
        self.children().filter(|child| child.age(self.asked.today()).is_none_or(|age| age < ALONE))
    }

    /// The grown-ups who live here. A grandmother with an account does not. Those who look after somebody do.
    pub fn at_home(&self) -> Vec<Uuid> {
        let carers: HashSet<Uuid> = self.people.iter().flat_map(|person| person.carers.iter().copied()).collect();
        let is_here =
            |person: &&Somebody| self.is_grown_up(person) && (carers.is_empty() || carers.contains(&person.id));
        self.people.iter().filter(is_here).map(|person| person.id).collect()
    }

    /// Whether somebody has to take them where they are going.
    pub fn is_little(&self, person: &Somebody) -> bool {
        let is_young = person.age(self.asked.today()).is_some_and(|age| age <= LITTLE);
        // Whoever has an account and is not that young gets there alone, also if a parent manages it.
        is_young || (!person.has_account && !person.carers.is_empty())
    }

    /// Who takes a child where it has to go: those who look after it, or every grown-up if nobody said who that is.
    pub fn takers(&self, child: &Somebody) -> Vec<Uuid> {
        if !child.carers.is_empty() {
            return child.carers.clone();
        }
        self.people.iter().filter(|person| self.is_grown_up(person)).map(|person| person.id).collect()
    }

    /// The children that whoever looks takes care of.
    pub fn my_little_ones(&self) -> impl Iterator<Item = &Somebody> {
        self.people.iter().filter(|person| self.is_little(person) && self.takers(person).contains(&self.me()))
    }

    /// What keeps somebody from doing something else then. `but` is what that would be.
    pub fn keeps(&self, person: Uuid, then: Span, but: &Plan) -> Option<&Plan> {
        self.plans.iter().find(|plan| {
            plan.takes_time()
                && plan.who.contains(&person)
                && plan.span().shares(then) > 0
                && (plan.it.event, plan.it.starts_at) != (but.it.event, but.it.starts_at)
        })
    }
}
