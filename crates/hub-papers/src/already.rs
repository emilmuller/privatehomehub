//! Notices when something is in a calendar or on a list already, because both parents got the same letter, or because it
//! came with an email that says what to do.

use std::collections::HashSet;

use hub_calendar::Calendars;
use hub_contacts::Contacts;
use hub_protocol::{
    calendar::{AgendaRequest, CalendarContent, EventDetails, Occurrence, When},
    contacts::Contact,
    papers::Suggested,
    to_dos::{Listed, NewTask},
};
use hub_to_dos::ToDos;
use jiff::{ToSpan, tz::TimeZone};

use crate::{Reader, Result, store::ProposalRow, understand::is_same_organization};

/// As far as an agenda goes at once.
const FURTHEST: i32 = 700;

pub struct Already {
    events: Vec<Occurrence>,
    tasks: Vec<Listed>,
    contacts: Vec<Contact>,
}

fn details(proposal: &ProposalRow) -> Option<&EventDetails> {
    match &proposal.what.0 {
        Suggested::Event(details) if proposal.is_open() => Some(details),
        _ => None,
    }
}

fn task(proposal: &ProposalRow) -> Option<&NewTask> {
    match &proposal.what.0 {
        Suggested::Task(task) if proposal.is_open() => Some(task),
        _ => None,
    }
}

fn contact(proposal: &ProposalRow) -> Option<&Contact> {
    match &proposal.what.0 {
        Suggested::Contact(contact) if proposal.is_open() => Some(contact),
        _ => None,
    }
}

impl Already {
    /// Looks once at everything that waiting proposals could be about.
    pub async fn look(
        calendars: &Calendars,
        to_dos: &ToDos,
        contacts: &Contacts,
        reader: Reader,
        proposals: &[ProposalRow],
        zone: &TimeZone,
    ) -> Result<Self> {
        let tasks = match proposals.iter().any(|proposal| task(proposal).is_some()) {
            true => to_dos.everything(reader.asking()).await?,
            false => vec![],
        };
        let contacts = match proposals.iter().any(|proposal| contact(proposal).is_some()) {
            true => contacts.all(reader.asking()).await?.contacts,
            false => vec![],
        };
        Ok(Self { events: events(calendars, reader, proposals, zone).await?, tasks, contacts })
    }

    /// The title of something that seems to be the same.
    pub fn like(&self, proposal: &ProposalRow) -> Option<String> {
        if let Some(task) = task(proposal) {
            let same = self.tasks.iter().find(|there| is_same_task(task, there))?;
            return Some(same.task.name.clone());
        }
        if let Some(contact) = contact(proposal) {
            return Some(self.contacts.iter().find(|there| is_same_organization(contact, there))?.name.clone());
        }
        let details = details(proposal)?;
        self.events.iter().find(|there| is_same(details, &there.title, &there.when)).map(|there| there.title.clone())
    }
}

/// What is on the days that waiting proposals are about.
async fn events(
    calendars: &Calendars,
    reader: Reader,
    proposals: &[ProposalRow],
    zone: &TimeZone,
) -> Result<Vec<Occurrence>> {
    let viewer = reader.viewer();
    let days = proposals.iter().filter_map(details).map(|details| details.when.start().date());
    let (Some(first), Some(last)) = (days.clone().min(), days.max()) else { return Ok(vec![]) };
    // What the hub works out itself, such as the weather, takes a while and is never what a letter is about.
    let mut there = calendars.calendars(viewer).await?;
    there.retain(|calendar| {
        !matches!(calendar.details.content, CalendarContent::Provided { .. } | CalendarContent::Combined { .. })
    });
    // Without any, it would mean all of them.
    if there.is_empty() {
        return Ok(vec![]);
    }
    // What is long over does not matter any more.
    let from = first.max(last.saturating_sub(FURTHEST.days()));
    let request = AgendaRequest {
        from,
        to: last.saturating_add(1.day()),
        time_zone: zone.iana_name().unwrap_or("UTC").into(),
        calendars: there.iter().map(|calendar| calendar.id).collect(),
    };
    Ok(calendars.agenda(viewer, &request).await?.occurrences)
}

/// One may say until when, and the other one not.
fn is_same_task(task: &NewTask, there: &Listed) -> bool {
    let is_other_day = task.due.zip(there.task.due).is_some_and(|(mine, theirs)| mine != theirs);
    !is_other_day && is_alike(&task.name, &there.task.name)
}

fn is_same(details: &EventDetails, title: &str, when: &When) -> bool {
    let (start, other) = (details.when.start(), when.start());
    let whole_day = matches!(details.when, When::Days { .. }) || matches!(when, When::Days { .. });
    if start.date() != other.date() || (!whole_day && start != other) {
        return false;
    }
    is_alike(&details.title, title)
}

fn is_alike(mine: &str, theirs: &str) -> bool {
    let (mine, theirs) = (words(mine), words(theirs));
    let shared = mine.intersection(&theirs).count();
    // Most words of the shorter one, because people write less than letters do.
    shared > 0 && shared * 5 >= mine.len().min(theirs.len()) * 3
}

fn words(title: &str) -> HashSet<String> {
    let words = title.split(|c: char| !c.is_alphanumeric()).filter(|word| word.chars().count() > 2);
    words.map(str::to_lowercase).collect()
}
