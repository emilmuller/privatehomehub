//! Notices when something is in a calendar already, because both parents got the same letter.

use std::collections::HashSet;

use hub_calendar::{Calendars, Viewer};
use hub_protocol::{
    calendar::{AgendaRequest, CalendarContent, EventDetails, Occurrence, When},
    papers::Suggested,
};
use jiff::{ToSpan, tz::TimeZone};

use crate::{Result, store::ProposalRow};

/// As far as an agenda goes at once.
const FURTHEST: i32 = 700;

pub struct Already(Vec<Occurrence>);

fn details(proposal: &ProposalRow) -> Option<&EventDetails> {
    match &proposal.what.0 {
        Suggested::Event(details) | Suggested::Reminder(details) if proposal.is_open() => Some(details),
        _ => None,
    }
}

impl Already {
    /// Looks once at all the days that waiting proposals are about.
    pub async fn look(
        calendars: &Calendars,
        viewer: Viewer,
        proposals: &[ProposalRow],
        zone: &TimeZone,
    ) -> Result<Self> {
        let days = proposals.iter().filter_map(details).map(|details| details.when.start().date());
        let (Some(first), Some(last)) = (days.clone().min(), days.max()) else { return Ok(Self(vec![])) };
        // What the hub works out itself, such as the weather, takes a while and is never what a letter is about.
        let mut there = calendars.calendars(viewer).await?;
        there.retain(|calendar| {
            !matches!(calendar.details.content, CalendarContent::Provided { .. } | CalendarContent::Combined { .. })
        });
        // Without any, it would mean all of them.
        if there.is_empty() {
            return Ok(Self(vec![]));
        }
        // What is long over does not matter any more.
        let from = first.max(last.saturating_sub(FURTHEST.days()));
        let request = AgendaRequest {
            from,
            to: last.saturating_add(1.day()),
            time_zone: zone.iana_name().unwrap_or("UTC").into(),
            calendars: there.iter().map(|calendar| calendar.id).collect(),
        };
        Ok(Self(calendars.agenda(viewer, &request).await?.occurrences))
    }

    /// The title of something that seems to be the same.
    pub fn like(&self, proposal: &ProposalRow) -> Option<String> {
        let details = details(proposal)?;
        self.0.iter().find(|there| is_same(details, &there.title, &there.when)).map(|there| there.title.clone())
    }
}

fn is_same(details: &EventDetails, title: &str, when: &When) -> bool {
    let (start, other) = (details.when.start(), when.start());
    let whole_day = matches!(details.when, When::Days { .. }) || matches!(when, When::Days { .. });
    if start.date() != other.date() || (!whole_day && start != other) {
        return false;
    }
    let (mine, theirs) = (words(&details.title), words(title));
    let shared = mine.intersection(&theirs).count();
    // Most words of the shorter one, because people write less than letters do.
    shared > 0 && shared * 5 >= mine.len().min(theirs.len()) * 3
}

fn words(title: &str) -> HashSet<String> {
    let words = title.split(|c: char| !c.is_alphanumeric()).filter(|word| word.chars().count() > 2);
    words.map(str::to_lowercase).collect()
}
