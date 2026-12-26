//! What the calendar knows about one person: what is on with them, and their birthday.

use std::{collections::HashSet, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Window, div, px};
use hub_app::{Account, Loaded, every_minute, online};
use hub_client::{
    Error, Session,
    protocol::{Audience, Person, calendar::*},
};
use hub_ui::{ActiveStyle, StyledText, high};
use jiff::{
    Timestamp, ToSpan, ZonedDateTime,
    civil::{Date, Time},
    tz::TimeZone,
};
use uuid::Uuid;

use crate::{
    TOPICS, next,
    tasks::{self, shows_what_ai_made},
    words,
};

/// How far ahead to look, in days, and how much of that is shown.
const AHEAD: i32 = 60;
const SHOWN: usize = 5;
/// The same where everybody is shown at once.
const IN_SHORT: usize = 2;

async fn ahead(session: Session) -> Result<next::Known, Error> {
    let today = ZonedDateTime::now().date();
    let request = AgendaRequest {
        from: today,
        to: words::days_after(today, AHEAD),
        time_zone: hub_client::time_zone(),
        calendars: vec![],
    };
    let (agenda, calendars, people) =
        tokio::try_join!(session.agenda(&request), session.calendars(), session.people())?;
    let people = people.into_iter().map(|person| person.person).collect();
    Ok(next::Known { occurrences: agenda.occurrences, calendars, people })
}

fn follow<V: 'static>(cx: &mut Context<V>, place: impl Fn(&mut V) -> &mut Loaded<next::Known> + Clone + 'static) {
    Loaded::follow_closely(cx, TOPICS, place, ahead, |known| shows_what_ai_made(&known.calendars));
}

/// Whom events are for.
#[derive(Clone, Copy)]
enum Whom {
    Person(Uuid),
    /// Whoever can see the calendars that they are in, such as a group.
    Everyone(Audience),
}

/// What is still to come for somebody, the first thing first. Something that repeats counts once, the next time it is
/// on.
fn with<'a>(
    whom: Whom,
    known: &'a next::Known,
    now: Timestamp,
    cx: &App,
) -> impl Iterator<Item = &'a Occurrence> + use<'a> {
    let mut seen = HashSet::new();
    let me = cx.global::<Account>().me.person.id;
    let is_for_them = move |it: &Occurrence| {
        let calendar = known.calendars.iter().find(|calendar| calendar.id == it.calendar);
        match whom {
            Whom::Person(id) => {
                it.whose(calendar, me).contains(&id) || it.guests.iter().any(|guest| guest.contact == id)
            }
            Whom::Everyone(audience) => calendar.is_some_and(|calendar| calendar.audience == audience),
        }
    };
    let is_ahead = move |it: &&Occurrence| {
        is_for_them(it)
            && it.status != EventStatus::Cancelled
            && it.look != Look::Task { done: true }
            && it.ends_at > now
    };
    known.occurrences.iter().filter(is_ahead).filter(move |it| seen.insert((it.event, it.title.clone())))
}

/// What is on with somebody in the next weeks.
pub fn next_with(person: Uuid, cx: &mut App) -> Entity<With> {
    ahead_for(Whom::Person(person), cx)
}

/// The same for the calendars of a group.
pub fn next_in(audience: Audience, cx: &mut App) -> Entity<With> {
    ahead_for(Whom::Everyone(audience), cx)
}

fn ahead_for(whom: Whom, cx: &mut App) -> Entity<With> {
    cx.new(|cx| {
        follow(cx, |this: &mut With| &mut this.known);
        With { whom, known: Loaded::Loading }
    })
}

pub struct With {
    whom: Whom,
    known: Loaded<next::Known>,
}

impl With {
    /// Whether there is nothing to show, now that the hub has said so.
    pub fn is_empty(&self, cx: &App) -> bool {
        let now = ZonedDateTime::now().timestamp();
        self.known.ready().is_none_or(|known| with(self.whom, known, now, cx).next().is_none())
    }
}

impl Render for With {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = ZonedDateTime::now();
        self.known.show(cx, |known| {
            let line = |(index, it): (usize, &Occurrence)| {
                let mut found = next::details(known, it.clone());
                // Whose window it is, everybody knows. Only who else is there says something.
                if let Whom::Person(person) = self.whom {
                    found.people.retain(|other| other.id != person);
                }
                next::line(index, false, found, &now, cx)
            };
            let lines: Vec<_> = with(self.whom, known, now.timestamp(), cx).take(SHOWN).enumerate().map(line).collect();
            let style = cx.style();
            let nothing = lines.is_empty().then(|| {
                // As far in as the lines.
                div()
                    .px(px(12.))
                    .text_body(&style)
                    .text_color(style.colors.text_secondary)
                    .child("No events in the next few weeks")
            });
            div().flex().flex_col().children(lines).children(nothing).into_any_element()
        })
    }
}

/// What comes next for everybody, for a page that shows them side by side.
pub struct Everybody {
    known: Loaded<next::Known>,
    /// What somebody has just ticked off. It stays in view for a moment.
    ticked: Vec<Occurrence>,
}

/// How long that is.
const LINGERS: Duration = Duration::from_millis(1600);

pub fn next_for_everybody(cx: &mut App) -> Entity<Everybody> {
    cx.new(|cx| {
        follow(cx, |this: &mut Everybody| &mut this.known);
        every_minute(cx);
        Everybody { known: Loaded::Loading, ticked: Vec::new() }
    })
}

impl Everybody {
    /// Always as high, so that nothing moves when it is there or when something is over.
    pub fn of(&self, person: Uuid, cx: &App) -> impl IntoElement + use<> {
        const LINE: f32 = 36.;
        let (style, now) = (cx.style(), ZonedDateTime::now());
        let known = self.known.ready();
        let lines: Vec<_> = known
            .into_iter()
            .flat_map(|known| {
                with(Whom::Person(person), known, now.timestamp(), cx).take(IN_SHORT).map(move |it| (known, it))
            })
            .enumerate()
            .map(|(index, (known, it))| next::short_line(index, next::details(known, it.clone()), &now, cx))
            .collect();
        let nothing = (known.is_some() && lines.is_empty()).then(|| {
            div().px(px(12.)).py(px(8.)).text_body(&style).text_color(style.colors.text_tertiary).child("No events")
        });
        div().flex().flex_col().h(high(LINE) * IN_SHORT as f32).children(lines).children(nothing)
    }
}

/// Something on a day, and whose time it takes.
pub struct Plan {
    pub occurrence: Occurrence,
    /// What to call it, and where it is.
    pub title: String,
    pub place: String,
    /// Its own colour, or else the one of its calendar.
    pub color: String,
    pub icon: Option<String>,
    /// Nobody, if it does not say. Then it is for everybody.
    pub whose: Vec<Uuid>,
    /// Something about the day itself, such as a holiday or a birthday, that takes nobody's time.
    pub is_mark: bool,
    /// Whether not everybody at home can see it.
    pub is_private: bool,
}

impl Plan {
    /// The same where anybody in the room can read along: when a private one is, but not what.
    pub fn covered(self) -> Self {
        if !self.is_private {
            return self;
        }
        let title = next::covered_title(&self.occurrence).into();
        Self { title, place: String::new(), icon: Some("🔒".into()), ..self }
    }
}

/// What of all this is on during a day, and whose time it takes.
pub(crate) fn plans_on(
    day: Date,
    zone: &TimeZone,
    occurrences: &[Occurrence],
    calendars: &[Calendar],
    cx: &App,
) -> Vec<Plan> {
    let me = cx.global::<Account>().me.person.id;
    let (from, to) = (hub_dates::day_start(day, zone), hub_dates::day_start(words::days_after(day, 1), zone));
    let plan = |it: &Occurrence| {
        let calendar = calendars.iter().find(|calendar| calendar.id == it.calendar);
        let is_mark = match calendar.map(|calendar| &calendar.details.content) {
            // The weather and the photos of a day have places of their own.
            Some(CalendarContent::Provided { .. }) if !it.look.is_happening() => return None,
            Some(CalendarContent::Events) => false,
            Some(
                CalendarContent::Holidays { .. } | CalendarContent::SpecialDays { .. } | CalendarContent::Live { .. },
            ) => true,
            _ => !it.look.is_happening(),
        };
        let color = it.color.clone().or_else(|| Some(calendar?.details.color.clone())).unwrap_or_default();
        let icon = it.icon.clone().or_else(|| calendar?.details.icon.clone());
        Some(Plan {
            title: it.title.clone(),
            place: it.location.clone(),
            whose: it.whose(calendar, me),
            occurrence: it.clone(),
            color,
            icon,
            is_mark,
            is_private: calendar.is_some_and(|calendar| calendar.audience != Audience::Home),
        })
    };
    // Something without a length is on, too.
    let is_on = |it: &&Occurrence| it.starts_at < to && (it.ends_at > from || it.starts_at >= from);
    let is_on = |it: &&Occurrence| it.status != EventStatus::Cancelled && is_on(it);
    occurrences.iter().filter(is_on).filter_map(plan).collect()
}

impl Everybody {
    /// `None` until the hub has answered.
    pub(crate) fn known(&self) -> Option<&next::Known> {
        self.known.ready()
    }

    pub fn is_known(&self) -> bool {
        self.known().is_some()
    }

    /// All that is on during a day, the first thing first. `None` until the hub has answered.
    pub fn on(&self, day: Date, cx: &App) -> Option<Vec<Plan>> {
        let known = self.known.ready()?;
        Some(plans_on(day, &TimeZone::system(), &known.occurrences, &known.calendars, cx))
    }

    /// Ticks something off, or takes the tick away again. It looks like that right away.
    pub fn tick(&mut self, task: &Occurrence, cx: &mut Context<Self>) {
        let Look::Task { done } = task.look else { return };
        let mark = move |this: &mut Self, task: &Occurrence, done: bool| {
            let Loaded::Ready(known) = &mut this.known else { return };
            for other in known.occurrences.iter_mut().filter(|other| is_same(other, task)) {
                other.look = Look::Task { done };
            }
        };
        mark(self, task, !done);
        self.ticked.retain(|other| !is_same(other, task));
        if !done {
            self.ticked.push(task.clone());
            let task = task.clone();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(LINGERS).await;
                let _ = this.update(cx, |this, cx| {
                    this.ticked.retain(|other| !is_same(other, &task));
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
        let call = online(cx, tasks::tick(&Account::session(cx), task));
        let task = task.clone();
        cx.spawn(async move |this, cx| {
            if call.await.is_err() {
                let _ = this.update(cx, |this, cx| {
                    mark(this, &task, done);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Whether somebody ticked it off a moment ago.
    pub(crate) fn is_just_ticked(&self, task: &Occurrence) -> bool {
        self.ticked.iter().any(|other| is_same(other, task))
    }

    /// Everybody at home, whoever is signed in first.
    pub fn people(&self, cx: &App) -> Vec<Person> {
        let me = cx.global::<Account>().me.person.id;
        let mut people: Vec<Person> = self.known.ready().into_iter().flat_map(|known| &known.people).cloned().collect();
        people.sort_by_key(|person| person.id != me);
        people
    }
}

/// Whether both are the same task, on the same day.
fn is_same(one: &Occurrence, other: &Occurrence) -> bool {
    (one.calendar, one.event, one.starts_at) == (other.calendar, other.event, other.starts_at)
        && one.title == other.title
}

/// When somebody turns how old.
#[derive(Debug, Clone, PartialEq)]
pub struct Birthday {
    pub person: Uuid,
    pub day: Date,
    /// Such as `turns 5`.
    pub words: String,
}

/// Everybody's next one. Whoever has none in there has not told.
pub async fn birthdays(session: Session) -> Result<Vec<Birthday>, Error> {
    let is_it = |calendar: &Calendar| matches!(&calendar.details.content, CalendarContent::Live { view } if view == "calendar_birthdays");
    let (calendars, people) = tokio::try_join!(session.calendars(), session.people())?;
    let calendars: Vec<_> = calendars.iter().filter(|calendar| is_it(calendar)).map(|calendar| calendar.id).collect();
    if calendars.is_empty() {
        return Ok(Vec::new());
    }
    let today = ZonedDateTime::now().date();
    let to = words::days_after(today, 366);
    let request = AgendaRequest { from: today, to, time_zone: hub_client::time_zone(), calendars };
    let agenda = session.agenda(&request).await?;
    let mut found: Vec<Birthday> = Vec::new();
    for occurrence in agenda.occurrences {
        let Some(person) = people.iter().find(|person| Some(person.person.id) == occurrence.event) else { continue };
        if found.iter().all(|other| other.person != person.person.id) {
            let words = occurrence.title.strip_prefix(&person.person.name).unwrap_or(&occurrence.title).trim();
            found.push(Birthday { person: person.person.id, day: occurrence.when.start().date(), words: words.into() });
        }
    }
    Ok(found)
}

/// Understands `text` as the day somebody was born. `None` if it does not say one.
pub async fn read_birthday(session: &Session, text: String) -> Result<Option<Date>, Error> {
    let today = ZonedDateTime::now().date();
    let now = today.to_datetime(Time::midnight());
    let typed = ReadText { text, now, time_zone: hub_client::time_zone(), clock_24: true };
    let draft = session.read_event(&typed).await?;
    // Whatever was not understood is still in the title.
    let day = Some(draft.when.start().date()).filter(|_| draft.title.is_empty());
    Ok(day.and_then(|day| born(day, today)))
}

/// The same, and tells the hub if it is a day.
pub async fn set_birthday(session: Session, person: Uuid, text: String) -> Result<Option<Date>, Error> {
    let day = read_birthday(&session, text).await?;
    if day.is_some() {
        session.set_birthday(person, day).await?;
    }
    Ok(day)
}

/// Somebody writes `85`, and it is understood as a year to come.
pub(crate) fn born(day: Date, today: Date) -> Option<Date> {
    let day = if day.year() > today.year() + 1 { day.checked_sub(100.years()).ok()? } else { day };
    (day <= today).then_some(day)
}
