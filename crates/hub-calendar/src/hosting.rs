//! Events to which somebody invites others by mail. `hub-mail` sends the invitations and hears the answers. This is what
//! it needs to know about an event for that.

use std::collections::HashMap;

use hub_protocol::{
    calendar::{EventDetails, EventStatus, Reply, When},
    contacts::Contact,
    mail::Changed,
};
use jiff::{Timestamp, civil::DateTime, tz::TimeZone};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub use crate::ics::inviting::{Letter, Replied, replied};
use crate::{
    Calendars, Result, Stores, Viewer,
    ics::{self, invited, inviting::invite},
    store::{Row, Store},
};

/// How many events the database finds at once.
const TOGETHER: usize = 100;

/// What the guests of an event get to know about it. Who comes from the home, reminders and everything else about it is
/// not their business.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Says {
    /// What every file about it calls it.
    pub uid: String,
    /// The event and those times of it that are different. Only one of these if the guests are only invited to that.
    parts: Vec<Part>,
    /// Where they can join on the internet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Part {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    original: Option<DateTime>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    skipped: Vec<DateTime>,
    details: EventDetails,
}

impl Part {
    fn of(row: &Row) -> Self {
        let mut skipped = row.skipped.clone();
        skipped.sort_unstable();
        let details = EventDetails {
            calendar: Uuid::nil(),
            color: None,
            icon: None,
            busy: true,
            reminders: vec![],
            people: vec![],
            guests: None,
            about: vec![],
            meeting: None,
            ..row.details()
        };
        Self { original: row.original, skipped, details }
    }
}

impl Says {
    fn details(&self) -> Option<&EventDetails> {
        Some(&self.parts.first()?.details)
    }

    pub fn title(&self) -> &str {
        self.details().map_or("", |details| &details.title)
    }

    pub fn place(&self) -> &str {
        self.details().map_or("", |details| &details.location)
    }

    pub fn notes(&self) -> &str {
        self.details().map_or("", |details| &details.notes)
    }

    /// The next time that it happens, or the last one if it is over, on the clocks of a time zone.
    pub fn next(&self, now: Timestamp, zone: &TimeZone) -> When {
        let nothing = || When::Days { first: Default::default(), last: Default::default() };
        self.details().map_or_else(nothing, |details| invited::next(details, now, zone))
    }

    /// When it is over for good. `None` if it goes on for years.
    pub fn ends_at(&self, now: Timestamp, zone: &TimeZone) -> Option<Timestamp> {
        let ends: Vec<_> = self.parts.iter().map(|part| invited::ends_at(&part.details, now, zone)).collect();
        ends.into_iter().collect::<Option<Vec<_>>>()?.into_iter().max()
    }

    /// How it repeats, in words.
    pub fn repeats(&self) -> Option<String> {
        let details = self.details()?;
        details.repeat.as_ref().map(|repeat| hub_dates::describe(&details.when, repeat))
    }

    pub fn is_cancelled(&self) -> bool {
        self.details().is_none_or(|details| details.status == EventStatus::Cancelled)
    }

    /// Which time it is about, if it is only one of something that repeats.
    pub fn original(&self) -> Option<DateTime> {
        self.parts.first()?.original
    }

    /// What is different from how it was.
    pub fn changed(&self, was: &Self) -> Vec<Changed> {
        let differs = |what: &dyn Fn(&Part) -> String| {
            self.parts.iter().map(what).collect::<Vec<_>>() != was.parts.iter().map(what).collect::<Vec<_>>()
        };
        let time = |part: &Part| {
            let EventDetails { when, repeat, status, .. } = &part.details;
            format!("{when:?} {repeat:?} {status:?} {:?} {:?}", part.original, part.skipped)
        };
        let is_elsewhere = differs(&|part| part.details.location.clone()) || self.link != was.link;
        [
            (Changed::Title, differs(&|part| part.details.title.clone())),
            (Changed::Time, differs(&time)),
            (Changed::Place, is_elsewhere),
            (Changed::Notes, differs(&|part| part.details.notes.clone())),
        ]
        .into_iter()
        .filter(|(_, differs)| *differs)
        .map(|(changed, _)| changed)
        .collect()
    }

    /// The file for the calendars of the guests.
    pub fn file(&self, letter: &Letter, zone: &TimeZone) -> Result<String> {
        let mut rows: Vec<Row> = vec![];
        for part in &self.parts {
            let mut row = Row::new(part.details.clone(), None);
            (row.uid, row.original, row.skipped) = (Some(self.uid.clone()), part.original, part.skipped.clone());
            row.series_id = part.original.map(|_| rows.first().map_or(Uuid::nil(), |series| series.id));
            // Many programs show nothing but the place.
            if row.location.is_empty() {
                row.location = self.link.clone().unwrap_or_default();
            }
            if letter.is_cancelled {
                row.status = EventStatus::Cancelled;
            }
            rows.push(row);
        }
        invite(&rows, self.link.as_deref(), letter, zone)
    }
}

/// An event with those who come to it from outside the home, as far as the person knows them.
#[derive(Debug, Clone)]
pub struct Hosted {
    pub says: Says,
    pub guests: Vec<Coming>,
    /// Contacts who come as well, but whom the person cannot see any more.
    pub unseen: Vec<Uuid>,
    /// Whether the person may change it. Otherwise it is not up to them who comes.
    pub is_theirs: bool,
    /// What it is one time of, if it is an event of its own because something is different then.
    pub series: Option<Uuid>,
    /// Whether they meet in the hub as well, so that guests can join with a link.
    pub has_meeting: bool,
}

/// A contact who comes to an event.
#[derive(Debug, Clone)]
pub struct Coming {
    pub contact: Contact,
    /// The person at home who has invited them by mail.
    pub invited_by: Option<Uuid>,
    /// What they said, in a mail or to somebody at home.
    pub reply: Option<Reply>,
}

impl Calendars {
    /// These events as their guests see them, by their ids. Those that are gone are not in it. If one is only a single time of
    /// something that repeats, those who are invited to all of it are left out.
    pub async fn hosted(&self, viewer: Viewer, events: &[Uuid]) -> Result<HashMap<Uuid, Hosted>> {
        let stores = self.stores(viewer).await?;
        let mut hosted = HashMap::new();
        for store in stores.all() {
            for some in events.chunks(TOGETHER) {
                for row in store.events(some).await? {
                    hosted.insert(row.id, stores.host(store, &row).await?);
                }
            }
        }
        Ok(hosted)
    }
}

impl Stores {
    async fn host(&self, store: &Store, row: &Row) -> Result<Hosted> {
        let series = match row.series_id {
            Some(series) => store.event(series).await?,
            None => None,
        };
        let ids: Vec<Uuid> = [row.id].into_iter().chain(row.series_id).collect();
        let mut guests = self.guests(&ids).await?;
        let others = row.series_id.and_then(|series| guests.remove(&series)).unwrap_or_default();
        let mut guests = guests.remove(&row.id).unwrap_or_default();
        let ties = self.ties.to(&[row.id]).await?.into_iter().map(|tie| tie.contact);
        let unseen = ties.filter(|contact| !guests.iter().any(|guest| guest.contact == *contact)).collect();
        guests.retain(|guest| !others.iter().any(|other| other.contact == guest.contact));
        let ids: Vec<Uuid> = guests.iter().map(|guest| guest.contact).collect();
        let mut contacts: HashMap<Uuid, Contact> = match ids.is_empty() {
            true => HashMap::new(),
            false => self.contacts(Some(&ids)).await?.into_iter().map(|one| (one.id, one)).collect(),
        };
        let coming = guests.into_iter().filter_map(|guest| {
            Some(Coming { contact: contacts.remove(&guest.contact)?, invited_by: guest.invited_by, reply: guest.reply })
        });
        let mut parts = vec![Part::of(row)];
        if row.repeat.is_some() {
            parts.extend(store.exceptions(row.id).await?.iter().map(Part::of));
        }
        Ok(Hosted {
            says: Says { uid: ics::uid(series.as_ref().unwrap_or(row)), parts, link: None },
            guests: coming.collect(),
            unseen,
            is_theirs: self.writable(row.calendar_id).await.is_ok(),
            series: row.series_id,
            has_meeting: row.meeting.is_some(),
        })
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::mail::{Answer, Guest, Party};

    use super::*;
    use crate::ics::invited::{Method, invited};

    fn says(repeat: Option<&str>) -> Says {
        let details = serde_json::json!({
            "calendar": Uuid::now_v7(), "title": "Dinner", "location": "At ours", "notes": "Bring slippers",
            "when": { "type": "times", "start": "2027-01-21T18:00:00", "end": "2027-01-21T20:00:00",
                "time_zone": "Europe/Oslo" },
            "repeat": repeat.map(|rule| serde_json::json!({ "type": "rule", "rule": rule })),
            "reminders": [30], "people": [{ "person": Uuid::now_v7() }],
        });
        let row = Row::new(serde_json::from_value(details).unwrap(), None);
        Says {
            uid: "dinner@bergs.example".into(),
            parts: vec![Part::of(&row)],
            link: Some("https://hub.example/meet#1".into()),
        }
    }

    fn letter<'a>(from: &'a Party, guests: &'a [Guest]) -> Letter<'a> {
        let at = "2027-01-02T10:00:00Z".parse().unwrap();
        Letter { from, guests, sequence: 3, is_cancelled: false, at }
    }

    #[test]
    fn guests_get_what_is_their_business() {
        let (bob, zone) = (Party::new("Bob Berg", "bob@bergs.example"), TimeZone::get("Europe/Oslo").unwrap());
        let guests = [
            Guest { party: Party::new("Kari Holm", "kari@holm.example"), answer: Some(Answer::Yes) },
            Guest { party: Party::new("", "erik@lund.example"), answer: None },
        ];
        let file = says(None).file(&letter(&bob, &guests), &zone).unwrap();
        assert!(!file.contains("VALARM"), "when it reminds the person is nobody's business\n{file}");
        let read = invited(&file, "UTC").unwrap().unwrap();
        assert_eq!((read.method, read.uid.as_str(), read.sequence), (Method::Request, "dinner@bergs.example", 3));
        assert_eq!(read.organizer.as_ref(), Some(&bob));
        assert_eq!(read.guests[1..], guests);
        assert_eq!(read.link.as_deref(), Some("https://hub.example/meet#1"));
        assert_eq!((read.details.title.as_str(), read.details.location.as_str()), ("Dinner", "At ours"));
        assert_eq!(&read.details.when, &says(None).details().unwrap().when);
        let gone = Letter { is_cancelled: true, ..letter(&bob, &guests) };
        let gone = says(None).file(&gone, &zone).unwrap();
        assert_eq!(invited(&gone, "UTC").unwrap().unwrap().method, Method::Cancel);
    }

    #[test]
    fn one_time_that_is_different_goes_along() {
        let (bob, zone) = (Party::new("Bob Berg", "bob@bergs.example"), TimeZone::get("Europe/Oslo").unwrap());
        let mut weekly = says(Some("FREQ=WEEKLY;COUNT=4"));
        let once = weekly.clone();
        let original = "2027-01-28T18:00:00".parse().unwrap();
        let mut part = says(None).parts.remove(0);
        (part.original, part.details.title) = (Some(original), "Dinner with cake".into());
        weekly.parts.push(part);
        let file = weekly.file(&letter(&bob, &[]), &zone).unwrap();
        assert_eq!(file.matches("UID:dinner@bergs.example").count(), 2, "{file}");
        assert!(file.contains("RECURRENCE-ID;TZID=Europe/Oslo:20270128T180000"), "{file}");
        assert_eq!(weekly.changed(&once), [Changed::Title, Changed::Time, Changed::Place, Changed::Notes]);
        // Whoever only comes this once hears nothing of the others.
        let only = Says { parts: weekly.parts.split_off(1), ..weekly };
        let file = only.file(&letter(&bob, &[]), &zone).unwrap();
        let read = invited(&file, "UTC").unwrap().unwrap();
        assert_eq!(
            (read.uid.as_str(), read.occurrence.as_deref()),
            ("dinner@bergs.example", Some("2027-01-28T17:00:00Z"))
        );
        assert!(read.details.repeat.is_none());
    }

    #[test]
    fn it_knows_what_is_different() {
        let was = says(None);
        assert!(was.changed(&was).is_empty());
        let mut now = was.clone();
        now.parts[0].details.location = "At the cabin".into();
        assert_eq!(now.changed(&was), [Changed::Place]);
        now.parts[0].details.when =
            When::Days { first: "2027-01-22".parse().unwrap(), last: "2027-01-22".parse().unwrap() };
        assert_eq!(now.changed(&was), [Changed::Time, Changed::Place]);
        // It is the same after it was kept.
        let kept: Says = serde_json::from_str(&serde_json::to_string(&now).unwrap()).unwrap();
        assert_eq!(kept, now);
    }

    #[test]
    fn answers_of_other_programs_are_understood() {
        // As Google Calendar writes it.
        let yes = "BEGIN:VCALENDAR\r\nPRODID:-//Google Inc//Google Calendar 70.9054//EN\r\nVERSION:2.0\r\n\
            CALSCALE:GREGORIAN\r\nMETHOD:REPLY\r\nBEGIN:VEVENT\r\nDTSTART:20270121T170000Z\r\nDTEND:20270121T190000Z\r\n\
            DTSTAMP:20270103T100000Z\r\nORGANIZER;CN=Bob Berg:mailto:bob@bergs.example\r\nUID:dinner@bergs.example\r\n\
            ATTENDEE;CUTYPE=INDIVIDUAL;ROLE=REQ-PARTICIPANT;PARTSTAT=ACCEPTED;CN=Kari Holm;X-NUM-GUESTS=0:\r\n mailto:Kari@Holm.example\r\n\
            COMMENT:We bring cake\r\nSEQUENCE:3\r\nSTATUS:CONFIRMED\r\nSUMMARY:Dinner\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let said = replied(yes, "Europe/Oslo").unwrap().unwrap();
        assert_eq!((said.uid.as_str(), said.sequence, said.answer), ("dinner@bergs.example", 3, Some(Answer::Yes)));
        assert_eq!(said.guest, Party::new("Kari Holm", "kari@holm.example"));
        assert_eq!((said.words.as_str(), said.title.as_str(), said.suggests), ("We bring cake", "Dinner", false));
        // Nobody takes it for an invitation, and an invitation for an answer.
        assert!(invited(yes, "UTC").unwrap().is_none());
        assert!(replied(&yes.replace("METHOD:REPLY", "METHOD:REQUEST"), "UTC").unwrap().is_none());
        let nothing = yes.replace("PARTSTAT=ACCEPTED", "PARTSTAT=NEEDS-ACTION");
        assert!(replied(&nothing, "UTC").unwrap().is_none());

        let other = yes.replace("METHOD:REPLY", "METHOD:COUNTER").replace("20270121T1", "20270122T1");
        let said = replied(&other, "UTC").unwrap().unwrap();
        assert!(said.suggests);
        assert_eq!(said.when.start().date(), "2027-01-22".parse().unwrap());
        // One time of something that repeats.
        let once = yes.replace("UID:", "RECURRENCE-ID:20270128T170000Z\r\nUID:");
        assert_eq!(replied(&once, "UTC").unwrap().unwrap().occurrence.as_deref(), Some("2027-01-28T17:00:00Z"));
    }
}
