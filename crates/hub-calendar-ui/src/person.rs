//! What the calendar knows about one person: what is on with them, and their birthday.

use std::collections::HashSet;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Window, div, px};
use hub_app::Loaded;
use hub_client::{Error, Session, protocol::calendar::*};
use hub_ui::{ActiveStyle, StyledText};
use jiff::{
    ToSpan, ZonedDateTime,
    civil::{Date, Time},
};
use uuid::Uuid;

use crate::{TOPICS, next, words};

/// How far ahead to look, in days, and how much of that is shown.
const AHEAD: i32 = 60;
const SHOWN: usize = 5;

/// What is on with somebody in the next weeks.
pub fn next_with(person: Uuid, cx: &mut App) -> Entity<With> {
    cx.new(|cx| {
        Loaded::follow(
            cx,
            TOPICS,
            |this: &mut With| &mut this.known,
            |session| async move {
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
            },
        );
        With { person, known: Loaded::Loading }
    })
}

pub struct With {
    person: Uuid,
    known: Loaded<next::Known>,
}

impl Render for With {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = ZonedDateTime::now();
        self.known.show(cx, |known| {
            let mut seen = HashSet::new();
            let is_with = |it: &&Occurrence| {
                it.people.iter().any(|who| who.person == self.person)
                    && it.status != EventStatus::Cancelled
                    && it.ends_at > now.timestamp()
            };
            // Something that repeats counts once, the next time it is on.
            let ahead = known.occurrences.iter().filter(is_with).filter(|it| seen.insert((it.event, it.title.clone())));
            let lines: Vec<_> = ahead
                .take(SHOWN)
                .enumerate()
                .map(|(index, it)| next::line(index, false, next::details(known, it.clone()), &now, cx))
                .collect();
            let style = cx.style();
            let nothing = lines.is_empty().then(|| {
                // As far in as the lines.
                div()
                    .px(px(12.))
                    .text_body(&style)
                    .text_color(style.colors.text_secondary)
                    .child("Nothing planned in the next weeks")
            });
            div().flex().flex_col().children(lines).children(nothing).into_any_element()
        })
    }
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
