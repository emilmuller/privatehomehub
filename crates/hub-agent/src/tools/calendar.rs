//! Looking at the calendar the way people see it. The database only knows the rules of what repeats, not the days that come
//! out of them. Changing it is work for [`super::event`].

use std::collections::HashMap;

use hub_attachments::thing;
use hub_calendar::{Overview, Own, Viewer, overview, special_days};
use hub_home::Home;
use hub_index::{Key, Reader};
use hub_protocol::{
    Audience,
    calendar::{AgendaRequest, EventStatus, Occurrence, Participant, When},
};
use hub_words::shortened;
use jiff::{ToSpan, civil::Date, tz::TimeZone};
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{Failure, Job, Output, Place, Work, attach};
use crate::{
    account::{Account, WorksFor},
    clock,
    secrecy::Secrecy,
};

const MOST: usize = 250;

#[derive(Deserialize, JsonSchema)]
pub struct AgendaInput {
    /// home for the family's calendars, private for all that the person sees.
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
    /// Only what has this in its title or place, or is with somebody of this name.
    #[serde(default)]
    text: Option<String>,
    /// Also special days such as easter-sunday and full-moon, with the ids that repeat can use.
    #[serde(default)]
    special_days: bool,
}

pub struct LookAtAgenda;

impl Job for LookAtAgenda {
    type Input = AgendaInput;
    const NAME: &'static str = "agenda";
    const ABOUT: &'static str = "Shows what is on in all calendars between two days, with birthdays, holidays and everything \
        that repeats, of which SQL only finds the first day. For every question about when something is or who has time, \
        and to check events you wrote.";

    fn title(input: &Self::Input) -> String {
        match input.until.filter(|until| *until != input.from) {
            Some(until) => format!("Checking the calendar from {} to {}", day(input.from), day(until)),
            None => format!("Checking the calendar for {}", day(input.from)),
        }
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        agenda(&work.account, input, &work.secrecy()).await
    }
}

/// What is on for somebody, with their own calendars: everything until `soon`, and then only what does not happen again and
/// again until `later`. With what somebody has noted about it, because that often says what has to be done.
pub async fn coming_up(account: &Account, from: Date, soon: Date, later: Date) -> Result<[String; 2], Failure> {
    let (found, zone) = look_into(account, Audience::Private, (from, later), vec![]).await?;
    let day = |occurrence: &Occurrence| zone.to_datetime(occurrence.starts_at).date();
    let is_single = |one: &Occurrence| one.event.is_some() && one.original.is_none();
    let (near, far): (Vec<_>, Vec<_>) = found.agenda.occurrences.iter().partition(|one| day(one) <= soon);
    let far: Vec<_> = far.into_iter().filter(|one| is_single(one)).collect();

    let ids: Vec<Uuid> = near.iter().chain(&far).filter_map(|one| one.event).collect();
    let mut notes = HashMap::new();
    let own = in_reach(account, Audience::Private).await?.into_iter().map(|(_, home)| home);
    for home in own.chain([account.home.home.clone()]) {
        let some: Vec<(Uuid, String)> =
            sqlx::query_as("select id, notes from events where id = any($1) and notes <> ''")
                .bind(&ids)
                .fetch_all(&mut *home.connection().await?)
                .await?;
        notes.extend(some);
    }
    let line = |one: &Occurrence| {
        let note = one.event.and_then(|id| notes.get(&id)).map(|note| format!(" · {}", shortened(note, 200)));
        format!("{}{}", line(one, &found, &zone), note.unwrap_or_default())
    };
    Ok([near, far].map(|some| days(&some, from, &zone, line)))
}

/// What has the calendars that show up besides those of the family.
pub async fn in_reach(account: &Account, database: Audience) -> Result<Vec<(Audience, Home)>, Failure> {
    Ok(match database {
        Audience::Home => vec![],
        Audience::Circle(_) => vec![(database, account.space(database).await?.home)],
        Audience::Private => {
            let all = account.databases().await?.into_iter();
            all.filter(|(audience, _)| *audience != Audience::Home).collect()
        }
    })
}

async fn look_into(
    account: &Account,
    database: Audience,
    (from, until): (Date, Date),
    calendars: Vec<Uuid>,
) -> Result<(Overview, TimeZone), Failure> {
    let zone = clock::zone(&account.time_zone().await?);
    let request = AgendaRequest {
        from,
        to: until.checked_add(1.day())?,
        time_zone: zone.iana_name().unwrap_or("UTC").into(),
        calendars,
    };
    // The private space of a chat belongs to everybody in it, and not to one account.
    let viewer = match account.works_for {
        WorksFor::Person { user, person } => Some(Viewer { user, person }),
        WorksFor::Chat(_) | WorksFor::Home | WorksFor::Group(_) => None,
    };
    let filled_by = (account.hub.calendar_providers.clone(), account.hub.linked.clone());
    let homes = in_reach(account, database).await?;
    let own = Own { viewer: viewer.filter(|_| !homes.is_empty()), homes };
    Ok((overview(account.home.home.clone(), own, filled_by, request, |_| true).await?, zone))
}

/// One line for each of them, under the day it begins on.
fn days(all: &[&Occurrence], from: Date, zone: &TimeZone, line: impl Fn(&Occurrence) -> String) -> String {
    let mut text = String::new();
    let mut last = None;
    for occurrence in all.iter().take(MOST) {
        // Something that began before belongs to the first day that is shown.
        let first = zone.to_datetime(occurrence.starts_at).date().max(from);
        if last.replace(first) != Some(first) {
            text.push_str(&format!("{}\n", first.strftime("%A %Y-%m-%d")));
        }
        text.push_str(&format!("- {}\n", line(occurrence)));
    }
    if all.is_empty() {
        text.push_str("No events.\n");
    }
    if all.len() > MOST {
        text.push_str(&format!("… and {} more. Ask for fewer days.\n", all.len() - MOST));
    }
    text
}

/// `known` is who may know of what has come up in the conversation so far.
async fn agenda(account: &Account, input: AgendaInput, known: &Secrecy) -> Result<Output, Failure> {
    let until = input.until.unwrap_or(input.from);
    let database = input.database.there(account).await?;
    let (found, zone) = look_into(account, database, (input.from, until), input.calendars).await?;
    let wanted = input.text.as_ref().map(|text| text.to_lowercase());
    let shown = |occurrence: &&Occurrence| {
        let has = |text: &str, wanted: &str| text.to_lowercase().contains(wanted);
        let is_with = |text: &str| names(occurrence, &found).any(|name| has(name, text));
        wanted
            .as_ref()
            .is_none_or(|text| has(&occurrence.title, text) || has(&occurrence.location, text) || is_with(text))
    };
    let all: Vec<&Occurrence> = found.agenda.occurrences.iter().filter(shown).collect();
    let audience = |occurrence: &Occurrence| {
        let calendar = found.calendars.iter().find(|calendar| calendar.id == occurrence.calendar);
        occurrence.audience.or(calendar.map(|calendar| calendar.audience)).unwrap_or(Audience::Home)
    };
    // Whoever sees an event may not know of everybody who comes.
    let known_to = |occurrence: &&Occurrence| {
        let guests: Vec<Audience> = occurrence.guests.iter().map(|guest| guest.audience).collect();
        guests.into_iter().chain([audience(occurrence)])
    };
    let secrecy: Secrecy = all.iter().flat_map(known_to).collect();
    let names = account.groups.names().await?;
    // What is only theirs is not told together with what the family sees, unless they ask for that.
    let reader = match database {
        Audience::Home => Reader::home(),
        Audience::Circle(id) => Reader::circle(id),
        Audience::Private => account.reader(),
    };
    let events: Vec<Key> = all.iter().take(MOST).filter_map(|one| one.event).map(thing).collect();
    let attachments = account.hub.linked.attachments.of(&reader, &events).await?;
    let attached = |event: Uuid| attachments.get(&thing(event)).map(|all| attach::listed(all, &names));
    let known_to = events.iter().filter_map(|event| attached(event.id)).map(|(_, known_to)| known_to);
    let secrecy = known_to.fold(secrecy, Secrecy::and);

    let mut text = days(&all, input.from, &zone, |occurrence| {
        let id = occurrence.event.map(|id| {
            let repeats = occurrence.original.map(|original| format!(", repeats, this one is {original}"));
            let attached = attached(id).map(|(all, _)| format!(" · attached: {}", all.join("; ")));
            format!(" · id {id}{}{}", repeats.unwrap_or_default(), attached.unwrap_or_default())
        });
        format!("{}{}", line(occurrence, &found, &zone), id.unwrap_or_default())
    });
    for problem in &found.agenda.problems {
        text.push_str(&format!("[Calendar {} is incomplete: {}]\n", problem.calendar, problem.reason));
    }
    text.push_str("\nCalendars:\n");
    // The names of what not everyone sees are only told together with what is in there, or where something as private has
    // come up already.
    let secrecy_now = known.clone().and(secrecy.clone());
    let (told, others): (Vec<_>, Vec<_>) =
        found.calendars.iter().partition(|calendar| secrecy_now.includes(calendar.audience));
    for calendar in told {
        let whose = names.of(calendar.audience);
        let kind = if calendar.details.content.can_change() { "takes events" } else { "fills itself" };
        text.push_str(&format!("- {} “{}” in {whose}, {kind}\n", calendar.id, calendar.details.name));
    }
    if !others.is_empty() {
        text.push_str(&format!(
            "[There are {} more that not everyone sees. Before you make a calendar, or put something private into one, look \
             them up with SQL in the table calendars of the database private.]\n",
            others.len()
        ));
    }
    if input.special_days {
        text.push_str("\nSpecial days, next time:\n");
        for special in special_days(input.from, &zone) {
            let next = special.next.first().map(ToString::to_string).unwrap_or_default();
            text.push_str(&format!("- {} {} ({}) {next}\n", special.id, special.name, special.tradition));
        }
    }
    Ok(Output::new(text, secrecy))
}

/// Who is there: people at home, and contacts that whoever asked can see.
fn names<'a>(occurrence: &'a Occurrence, found: &'a Overview) -> impl Iterator<Item = &'a str> {
    let known = |one: &Participant| found.people.iter().find(|person| person.id == one.person);
    let people = occurrence.people.iter().filter_map(known).map(|person| person.name.as_str());
    people.chain(occurrence.guests.iter().map(|guest| guest.name.as_str()))
}

fn day(day: Date) -> String {
    day.strftime("%-d %B").to_string()
}

/// Such as `16:00–17:00 Swimming · Kids · at Swimming hall · with Emma`.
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
        // What another part of the hub says there is often not a place.
        let at = if occurrence.event.is_some() { "at " } else { "" };
        parts.push(format!("{at}{}", occurrence.location));
    }
    if !occurrence.notes.is_empty() {
        parts.push(occurrence.notes.clone());
    }
    let names: Vec<&str> = names(occurrence, found).collect();
    if !names.is_empty() {
        parts.push(format!("with {}", names.join(", ")));
    }
    match occurrence.status {
        EventStatus::Confirmed => {}
        EventStatus::Tentative => parts.push("not certain yet".into()),
        EventStatus::Cancelled => parts.push("cancelled".into()),
    }
    parts.join(" · ")
}
