//! Looking at the calendar the way people see it. Changing it is work for `change_data`, but the database only knows the
//! rules of what repeats, not the days that come out of them.

use hub_calendar::{Overview, Own, Viewer, overview, special_days};
use hub_protocol::calendar::{AgendaRequest, Audience, EventStatus, Occurrence, When};
use jiff::{ToSpan, civil::Date, tz::TimeZone};
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{Failure, Job, Output, Place, Work};
use crate::{
    account::{Account, WorksFor},
    clock,
};

const MOST: usize = 250;

#[derive(Deserialize, JsonSchema)]
pub struct AgendaInput {
    /// home for the calendars of the family, private for the person's own ones together with those of the family.
    database: Place,
    /// Such as 2026-12-24.
    #[schemars(with = "String")]
    from: Date,
    /// The last day. Only one day when left out.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    until: Option<Date>,
    /// Only these calendars, by id.
    #[serde(default)]
    calendars: Vec<Uuid>,
    /// Only what has this in its title or place.
    #[serde(default)]
    text: Option<String>,
    /// True to also get the ids and dates of all special days, such as easter-sunday and full-moon. A calendar with the
    /// content special_days shows them, and repeat can be relative to them.
    #[serde(default)]
    special_days: bool,
}

pub struct LookAtAgenda;

impl Job for LookAtAgenda {
    type Input = AgendaInput;
    const NAME: &'static str = "agenda";
    const ABOUT: &'static str = "Shows what is on in the calendar between two days: every occurrence of what repeats, \
        birthdays, public holidays, moon phases and what comes from calendars on the internet. Use it instead of SQL for every \
        question about what happens when or who has time, and to check events you wrote. The table events alone only \
        has the first day of what repeats.";

    fn title(input: &Self::Input) -> String {
        match input.until.filter(|until| *until != input.from) {
            Some(until) => format!("Looking at the calendar from {} to {}", day(input.from), day(until)),
            None => format!("Looking at the calendar for {}", day(input.from)),
        }
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        agenda(&work.account, input).await
    }
}

/// Everything that is on for somebody between two days, with their own calendars.
pub async fn coming_up(account: &Account, from: Date, until: Date) -> Result<String, Failure> {
    let database = Place::Private;
    let input = AgendaInput { database, from, until: Some(until), calendars: vec![], text: None, special_days: false };
    let agenda = agenda(account, input).await?.text;
    Ok(agenda.split("\nCalendars:\n").next().unwrap_or_default().trim().to_owned())
}

async fn agenda(account: &Account, input: AgendaInput) -> Result<Output, Failure> {
    let zone = clock::zone(&account.books.time_zone().await?);
    let until = input.until.unwrap_or(input.from);
    let request = AgendaRequest {
        from: input.from,
        to: until.checked_add(1.day())?,
        time_zone: zone.iana_name().unwrap_or("UTC").into(),
        calendars: input.calendars,
    };
    let with_own = input.database == Place::Private;
    // The private space of a chat belongs to everybody in it, and not to one account.
    let viewer = match account.works_for {
        WorksFor::Person { user, person } => Some(Viewer { user, person }),
        WorksFor::Chat(_) | WorksFor::Home => None,
    };
    let providers = account.hub.calendar_providers.clone();
    let own = Own { home: account.private.home.clone(), is_shown: with_own, viewer };
    let found = overview(account.home.home.clone(), own, providers, request).await?;
    let wanted = input.text.as_ref().map(|text| text.to_lowercase());
    let shown = |occurrence: &&Occurrence| {
        let has = |text: &str, wanted: &str| text.to_lowercase().contains(wanted);
        wanted.as_ref().is_none_or(|text| has(&occurrence.title, text) || has(&occurrence.location, text))
    };
    let all: Vec<&Occurrence> = found.agenda.occurrences.iter().filter(shown).collect();
    let is_own =
        |id: Uuid| found.calendars.iter().any(|calendar| calendar.id == id && calendar.audience == Audience::OnlyMe);
    let private = all.iter().any(|occurrence| is_own(occurrence.calendar));

    let mut text = String::new();
    let mut last = None;
    for occurrence in all.iter().take(MOST) {
        // Something that began before belongs to the first day that is shown.
        let first = zone.to_datetime(occurrence.starts_at).date().max(input.from);
        if last.replace(first) != Some(first) {
            text.push_str(&format!("{}\n", first.strftime("%A %Y-%m-%d")));
        }
        text.push_str(&format!("- {}\n", line(occurrence, &found, &zone)));
    }
    if all.is_empty() {
        text.push_str("Nothing is on.\n");
    }
    if all.len() > MOST {
        text.push_str(&format!("… and {} more. Ask for fewer days.\n", all.len() - MOST));
    }
    for problem in &found.agenda.problems {
        text.push_str(&format!("[Calendar {} is not complete: {}]\n", problem.calendar, problem.reason));
    }
    text.push_str("\nCalendars:\n");
    // The names of the person's own ones are only told together with what is in them.
    for calendar in found.calendars.iter().filter(|calendar| private || calendar.audience == Audience::Family) {
        let whose = if calendar.audience == Audience::Family { "home" } else { "private" };
        let kind = if calendar.details.content.can_change() { "takes events" } else { "fills itself" };
        text.push_str(&format!("- {} “{}” in {whose}, {kind}\n", calendar.id, calendar.details.name));
    }
    if input.special_days {
        text.push_str("\nSpecial days, next time:\n");
        for special in special_days(input.from, &zone) {
            let next = special.next.first().map(ToString::to_string).unwrap_or_default();
            text.push_str(&format!("- {} {} ({}) {next}\n", special.id, special.name, special.tradition));
        }
    }
    Ok(Output { text, private })
}

fn day(day: Date) -> String {
    day.strftime("%-d %B").to_string()
}

/// Such as `16:00–17:00 Swimming · Kids · at Swimming hall · with Emma · id …`.
fn line(occurrence: &Occurrence, found: &Overview, zone: &TimeZone) -> String {
    let when = match &occurrence.when {
        When::Days { first, last } if first == last => "all day".into(),
        When::Days { first, last } => format!("{first} to {last}"),
        When::Times { .. } => {
            let (start, end) = (zone.to_datetime(occurrence.starts_at), zone.to_datetime(occurrence.ends_at));
            let end_format = if start.date() == end.date() { "%H:%M" } else { "%Y-%m-%d %H:%M" };
            format!("{}–{}", start.strftime("%H:%M"), end.strftime(end_format))
        }
    };
    let mut parts = vec![format!("{when} {}", occurrence.title)];
    if let Some(moment) = occurrence.moment {
        parts.push(format!("exactly at {}", zone.to_datetime(moment).strftime("%H:%M")));
    }
    parts.extend(found.calendars.iter().find(|c| c.id == occurrence.calendar).map(|c| c.details.name.clone()));
    if !occurrence.location.is_empty() {
        parts.push(format!("at {}", occurrence.location));
    }
    let names: Vec<&str> = occurrence
        .people
        .iter()
        .filter_map(|one| found.people.iter().find(|person| person.id == one.person))
        .map(|person| person.name.as_str())
        .collect();
    if !names.is_empty() {
        parts.push(format!("with {}", names.join(", ")));
    }
    match occurrence.status {
        EventStatus::Confirmed => {}
        EventStatus::Tentative => parts.push("not certain yet".into()),
        EventStatus::Cancelled => parts.push("cancelled".into()),
    }
    if let Some(id) = occurrence.event {
        let repeats = occurrence.original.map(|original| format!(", repeats, this one is {original}"));
        parts.push(format!("id {id}{}", repeats.unwrap_or_default()));
    }
    parts.join(" · ")
}
