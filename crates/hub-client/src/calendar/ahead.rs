//! What is to come: for everybody, for one event, and the birthdays.

use hub_protocol::{Person, calendar::*};
use jiff::{
    ToSpan, ZonedDateTime,
    civil::{Date, Time},
};
use uuid::Uuid;

use super::time_zone;
use crate::{Error, Session};

/// When somebody turns how old.
#[derive(Debug, Clone, PartialEq)]
pub struct Birthday {
    pub person: Uuid,
    pub day: Date,
    /// Such as `turns 5`.
    pub words: String,
}

impl Session {
    /// Everything in the next `days`, with the calendars and the people that it belongs to.
    pub async fn ahead(&self, days: i32) -> Result<(Vec<Occurrence>, Vec<Calendar>, Vec<Person>), Error> {
        let today = ZonedDateTime::now().date();
        let request = AgendaRequest {
            from: today,
            to: today.saturating_add(days.days()),
            time_zone: time_zone(),
            calendars: vec![],
        };
        let (agenda, calendars, people) = tokio::try_join!(self.agenda(&request), self.calendars(), self.people())?;
        Ok((agenda.occurrences, calendars, people.into_iter().map(|person| person.person).collect()))
    }

    /// The first time that an event happens within so many days.
    pub async fn first_of(&self, event: Uuid, from: Date, days: i32) -> Result<Option<Occurrence>, Error> {
        let to = from.saturating_add(days.days());
        let request = AgendaRequest { from, to, time_zone: time_zone(), calendars: vec![] };
        let mut found = self.agenda(&request).await?.occurrences.into_iter();
        Ok(found.find(|occurrence| occurrence.event == Some(event)))
    }

    /// Everybody's next birthday. Whoever is missing has not told when it is.
    pub async fn birthdays(&self) -> Result<Vec<Birthday>, Error> {
        let has_them = |calendar: &Calendar| matches!(&calendar.details.content, CalendarContent::Live { view } if view == "calendar_birthdays");
        let (calendars, people) = tokio::try_join!(self.calendars(), self.people())?;
        let calendars: Vec<_> =
            calendars.iter().filter(|calendar| has_them(calendar)).map(|calendar| calendar.id).collect();
        if calendars.is_empty() {
            return Ok(Vec::new());
        }
        let today = ZonedDateTime::now().date();
        let to = today.saturating_add(366.days());
        let request = AgendaRequest { from: today, to, time_zone: time_zone(), calendars };
        let agenda = self.agenda(&request).await?;
        let mut found: Vec<Birthday> = Vec::new();
        for occurrence in agenda.occurrences {
            let Some(person) = people.iter().find(|person| Some(person.person.id) == occurrence.event) else {
                continue;
            };
            if found.iter().all(|other| other.person != person.person.id) {
                let words = occurrence.title.strip_prefix(&person.person.name).unwrap_or(&occurrence.title).trim();
                let day = occurrence.when.start().date();
                found.push(Birthday { person: person.person.id, day, words: words.into() });
            }
        }
        Ok(found)
    }

    /// Understands `text` as the day somebody was born. `None` if it does not say one.
    pub async fn read_birthday(&self, text: String) -> Result<Option<Date>, Error> {
        let today = ZonedDateTime::now().date();
        let now = today.to_datetime(Time::midnight());
        let draft = self.read_event(&ReadText { text, now, time_zone: time_zone(), clock_24: true }).await?;
        // Whatever was not understood is still in the title.
        let day = Some(draft.when.start().date()).filter(|_| draft.title.is_empty());
        Ok(day.and_then(|day| born(day, today)))
    }

    /// The same, and tells the hub if it is a day.
    pub async fn write_birthday(&self, person: Uuid, text: String) -> Result<Option<Date>, Error> {
        let day = self.read_birthday(text).await?;
        if day.is_some() {
            self.set_birthday(person, day).await?;
        }
        Ok(day)
    }
}

/// Somebody writes `85`, and it is understood as a year to come.
fn born(day: Date, today: Date) -> Option<Date> {
    let day = if day.year() > today.year() + 1 { day.checked_sub(100.years()).ok()? } else { day };
    (day <= today).then_some(day)
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn nobody_is_born_in_the_future() {
        let today = date(2026, 12, 26);
        assert_eq!(born(date(2085, 5, 3), today), Some(date(1985, 5, 3)));
        assert_eq!(born(date(2014, 5, 3), today), Some(date(2014, 5, 3)));
        assert_eq!(born(date(2027, 5, 3), today), None);
    }
}
