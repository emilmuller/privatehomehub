//! Adding, changing and deleting events.
//!
//! SQL could do it as well, but an event has a time zone, a rule for how it repeats and occurrences that differ from it, and
//! describing all of that to the AI costs more than everything else about most requests. What it does goes the same way as
//! SQL that the AI writes: the same people are asked, the same things can be undone, and it hears what a change leads to.

use hub_attachments::thing;
use hub_calendar::{
    plan::{Planned, Planner, Which},
    special_days,
};
use hub_index::{Key, Reader};
use hub_protocol::{
    Audience,
    ai::Area,
    attachments::ChangeAttachments,
    calendar::{Calendar, EventDetails, EventStatus, Guest, Participant, Repeat, Reply, Scope, When},
    contacts::Contact,
};
use jiff::{
    Timestamp, ToSpan,
    civil::{Date, DateTime, Time},
    tz::TimeZone,
};
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{
    Failure, Job, Output, Request, Shown, Work,
    attach::{self, Wanted, What},
    calendar::in_reach,
    data::{Change, Mode},
    find, place,
};
use crate::{
    account::{Account, WorksFor},
    clock,
};

#[derive(Deserialize, JsonSchema)]
pub struct EventInput {
    /// Of the event to change, from agenda or search. Leave it out for a new one. Then give only what should be different.
    #[serde(default)]
    id: Option<Uuid>,
    #[serde(flatten)]
    which: Occurrence,
    /// The name or id of a calendar that takes events. Whoever sees the calendar sees the event. A new event needs it.
    #[serde(default)]
    calendar: Option<String>,
    #[serde(default)]
    title: Option<String>,
    /// As clocks show it there: 2026-01-06T16:00, or 2026-01-06 for a whole day.
    #[serde(default)]
    start: Option<String>,
    /// The same way, and included if it is a day. When left out, it lasts as long as before, or an hour.
    #[serde(default)]
    end: Option<String>,
    /// Such as Asia/Tokyo, if it is not where the person is.
    #[serde(default)]
    time_zone: Option<String>,
    /// An iCalendar rule such as FREQ=WEEKLY;BYDAY=TU;UNTIL=20260630. Or the id of a special day from agenda, also with
    /// days before or after it: easter-sunday -2. Or no.
    #[serde(default)]
    repeat: Option<String>,
    #[serde(default)]
    location: Option<String>,
    #[serde(default)]
    notes: Option<String>,
    /// The names of everyone who takes part: people at home, and anyone from contacts.find. Only those who can see a guest
    /// see that they come. If a guest is private, choose a private calendar or a title without the name.
    #[serde(default)]
    people: Option<Vec<String>>,
    /// Minutes before the start. For whole days, -540 is at nine that morning.
    #[serde(default)]
    reminders: Option<Vec<i32>>,
    /// Not certain yet.
    #[serde(default)]
    tentative: Option<bool>,
    /// What belongs to it, such as the ticket, the email or the web page that you have it from, in addition to what is
    /// attached already. Each is an id from another tool, also of a file in an email or a chat, or a web address, which can
    /// have a name: [Check in](https://…).
    #[serde(default)]
    attachments: Vec<What>,
    #[serde(default)]
    mode: Mode,
}

/// Which time of an event that repeats.
#[derive(Debug, Clone, Copy, Default, Deserialize, JsonSchema)]
pub struct Occurrence {
    /// One time of an event that repeats, as agenda says it after “this one is”.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    occurrence: Option<DateTime>,
    /// Which times it is about. Only this one when left out, or all of them if there is no occurrence.
    #[serde(default)]
    scope: Option<Times>,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Times {
    This,
    ThisAndLater,
    All,
}

impl Occurrence {
    fn of(self, id: Uuid) -> Which {
        let scope = match (self.scope, self.occurrence) {
            (Some(Times::This), _) | (None, Some(_)) => Scope::This,
            (Some(Times::ThisAndLater), _) => Scope::ThisAndLater,
            (Some(Times::All), _) | (None, None) => Scope::All,
        };
        Which { id, original: self.occurrence, scope }
    }
}

pub struct SaveEvent;

impl Job for SaveEvent {
    type Input = EventInput;
    const NAME: &'static str = "save_event";
    const ABOUT: &'static str = "Adds an event to a calendar, or changes one. It tells you what that leads to, such as \
        that someone is somewhere else then. If the event comes from a document, an email or a web page, attach that, so \
        that they have it at hand when they need it.";
    const CHANGES: bool = true;
    const UNASKED: Option<Area> = Some(Area::Plans);

    fn title(input: &Self::Input) -> String {
        let doing = match (input.mode, input.id) {
            (Mode::Try, _) => "Checking",
            (_, None) => "Adding",
            _ => "Changing",
        };
        match &input.title {
            Some(title) => format!("{doing} the event “{title}”"),
            None => format!("{doing} an event"),
        }
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        save(work, input).await?.change.permission(work).await
    }

    async fn preview(work: &Work, input: &Self::Input) -> Result<Option<Shown>, Failure> {
        save(work, input).await?.change.preview(work).await
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        save(work, &input).await?.run(work).await
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct DeleteInput {
    id: Uuid,
    /// What it is called.
    title: String,
    #[serde(flatten)]
    which: Occurrence,
    #[serde(default)]
    mode: Mode,
}

pub struct DeleteEvent;

impl Job for DeleteEvent {
    type Input = DeleteInput;
    const NAME: &'static str = "delete_event";
    const ABOUT: &'static str = "Deletes an event, or some of the times it repeats.";
    const CHANGES: bool = true;
    const UNASKED: Option<Area> = Some(Area::Plans);

    fn title(input: &Self::Input) -> String {
        let doing = if input.mode == Mode::Try { "Checking" } else { "Deleting" };
        format!("{doing} the event “{}”", input.title)
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        delete(work, input).await?.change.permission(work).await
    }

    async fn preview(work: &Work, input: &Self::Input) -> Result<Option<Shown>, Failure> {
        delete(work, input).await?.change.preview(work).await
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        delete(work, &input).await?.run(work).await
    }
}

/// What is about to happen to an event.
struct Plan {
    planner: Planner,
    planned: Planned,
    change: Change,
    attach: Wanted,
}

impl Plan {
    async fn new(
        work: &Work,
        (planner, planned): (Planner, Planned),
        (summary, mode): (String, Mode),
        done: &str,
    ) -> Result<Self, Failure> {
        let details = in_words(&work.account, &planned).await?;
        let id = if done == DELETED { String::new() } else { format!("\nIts id is {}.", planned.event) };
        let change = Change {
            spot: planned.calendar.audience.into(),
            summary,
            statements: planned.statements.clone(),
            says: Some(format!("{done}\n{details}{id}")),
            details,
            mode,
            sources: Vec::new(),
            from_page: None,
            is_small: true,
            is_newer: false,
        };
        Ok(Self { planner, planned, change, attach: Wanted::default() })
    }

    /// The same with these attached to the event as well.
    fn attaching(mut self, attach: Wanted) -> Self {
        // A yes is about what others see, and they do not see these.
        let seen = attach.seen_by_others(self.planned.calendar.audience);
        if !seen.is_empty() {
            self.change.details += &format!("\nAttachments: {}", seen.join(", "));
        }
        Self { attach, ..self }
    }

    async fn run(self, work: &Work) -> Result<Output, Failure> {
        let Self { planner, planned, change, attach } = self;
        let is_now = change.mode == Mode::Now;
        // Whoever sees the event may not know of everybody who comes.
        let known_to = planned.details.guests.iter().flatten().map(|guest| guest.audience).collect();
        let mut attached = Vec::new();
        if !is_now {
            if !attach.is_empty() {
                attached.push(format!("It would have these attachments: {}", attach.names().join(", ")));
            }
            let Output { text, secrecy, .. } = change.run(work).await?;
            attached.insert(0, text);
            return Ok(Output::new(attached.join("\n"), secrecy.and(known_to)));
        }
        // If one of them cannot be saved, there is no event without it either.
        let (attach, saved) = attach.saved(work).await?;
        attached.extend(saved);
        planner.prepare(&planned, author(&work.account)).await?;
        let Output { text, secrecy, .. } = change.run(work).await?;
        attached.insert(0, text);
        let mut secrecy = secrecy.and(known_to);
        if !attach.is_empty() {
            let reader = find::reader(work).await?;
            let back = attach_to(work, &planner, &reader, planned.event, &attach).await?;
            attach::can_go_back(work, back).await?;
            let there = work.account.hub.linked.attachments.to(&reader, &thing(planned.event)).await?;
            let (lines, known_to) = attach::listed(&there, &work.account.groups.names().await?);
            attached.push(format!("Attached to it now:\n- {}", lines.join("\n- ")));
            secrecy = secrecy.and(known_to);
        }
        Ok(Output::new(attached.join("\n"), secrecy))
    }
}

/// Attaches something to an event and removes something from it. Returns what undoes it.
pub(super) async fn change_attachments(
    work: &Work,
    reader: &Reader,
    event: Uuid,
    change: &ChangeAttachments,
) -> Result<Vec<(Key, ChangeAttachments)>, Failure> {
    let (planner, _) = planner(work).await?;
    attach_to(work, &planner, reader, event, change).await
}

async fn attach_to(
    work: &Work,
    planner: &Planner,
    reader: &Reader,
    event: Uuid,
    change: &ChangeAttachments,
) -> Result<Vec<(Key, ChangeAttachments)>, Failure> {
    let back = planner.attach(reader, work.account.user(), event, change).await?;
    Ok(back.into_iter().map(|(event, back)| (thing(event), back)).collect())
}

const SAVED: &str = "Saved:";
const DELETED: &str = "Deleted:";

/// Everything that whoever the AI works for can see, or only what the whole home sees if another app may not see more.
async fn planner(work: &Work) -> Result<(Planner, TimeZone), Failure> {
    let account = &work.account;
    let own = in_reach(account, if work.is_outside { Audience::Home } else { Audience::Private }).await?;
    let zone = clock::zone(&account.time_zone().await?);
    Ok((Planner::new(account.home.home.clone(), own, account.hub.linked.clone()).await?, zone))
}

/// Who adds something, if it is a person.
fn author(account: &Account) -> Option<Uuid> {
    match account.works_for {
        WorksFor::Person { person, .. } => Some(person),
        _ => None,
    }
}

/// The one guest with this name, or this first name.
fn contact<'a>(all: &'a [Contact], name: &str) -> Option<&'a Contact> {
    let wanted = name.trim().to_lowercase();
    let one = |is_it: &dyn Fn(&str) -> bool| {
        let mut fits = all.iter().filter(|contact| is_it(&contact.name.trim().to_lowercase()));
        fits.next().filter(|_| fits.next().is_none())
    };
    one(&|name| name == wanted).or_else(|| one(&|name| name.split_whitespace().next() == Some(wanted.as_str())))
}

/// Guests can be known to fewer people than the event, so its title must not tell the others about them.
fn check_title(title: &str, guests: &[Guest], calendar: &Calendar) -> Result<(), Failure> {
    let title = title.to_lowercase();
    let mut hidden = guests.iter().filter(|guest| !calendar.audience.is_within(guest.audience));
    let named = hidden.find(|guest| {
        guest
            .name
            .to_lowercase()
            .split_whitespace()
            .next()
            .is_some_and(|first| title.split(|letter: char| !letter.is_alphanumeric()).any(|word| word == first))
    });
    match named {
        None => Ok(()),
        Some(Guest { name, .. }) => Err(Failure(format!(
            "Not everyone who sees “{}” can see {name}, and the title names them. Choose a calendar that only \
             the person sees, or a title without the name",
            calendar.details.name
        ))),
    }
}

async fn save(work: &Work, input: &EventInput) -> Result<Plan, Failure> {
    let account = &work.account;
    let (planner, zone) = planner(work).await?;
    let calendar = match &input.calendar {
        Some(calendar) => Some(called(account, &planner.calendars().await?, calendar).await?),
        None => None,
    };
    let mut people = None;
    let mut guests = vec![];
    if let Some(names) = &input.people {
        let contacts = planner.contacts().await?;
        let mut ids = vec![];
        for name in names {
            match (place::person(account, name).await, contact(&contacts, name)) {
                (Ok(id), _) => ids.push(id),
                (Err(_), Some(Contact { id, name, audience, .. })) => {
                    guests.push(Guest::new(*id, name.clone(), *audience));
                }
                (Err(failure), None) => return Err(failure),
            }
        }
        people = Some(ids);
    }
    let edit = |now: EventDetails| edited(now, input, calendar, people, &zone);
    let mut later = String::new();
    let planned = match input.id {
        Some(id) => {
            // What is wrong with the input is for the AI, whatever the calendar makes of it.
            let mut wrong = None;
            let change = planner.change(input.which.of(id), &zone, |now| {
                edit(now.clone()).or_else(|failure| {
                    wrong = Some(failure);
                    Ok(now)
                })
            });
            let planned = change.await;
            if let Some(failure) = wrong {
                return Err(failure);
            }
            let planned = planned?;
            // This can be undone together with everything else about the event, and who comes is not a part of it.
            let there = planned.details.guests.as_deref().unwrap_or_default();
            let is_there = |guest: &&Guest| there.iter().any(|other| other.contact == guest.contact);
            for Guest { contact, name, .. } in guests.iter().filter(|guest| !is_there(guest)) {
                later.push_str(&format!(
                    "\n{name} doesn't live here and is not in it yet. Add them with guests.add in use_calendars: {{ id: {}, contact: \
                     {contact} }}",
                    planned.event
                ));
            }
            planned
        }
        None => {
            let Some(calendar) = calendar else {
                let there = listed(account, &planner.calendars().await?).await?;
                return Err(Failure(format!("Say in which calendar. These take events:\n{there}")));
            };
            if input.title.is_none() || input.start.is_none() {
                return Err(Failure("A new event needs a title and a start".into()));
            }
            let details = EventDetails { guests: Some(guests), ..edit(blank(calendar))? };
            let planned = planner.add(details, author(account), &zone).await?;
            check_title(
                &planned.details.title,
                planned.details.guests.as_deref().unwrap_or_default(),
                &planned.calendar,
            )?;
            planned
        }
    };
    let title = &planned.details.title;
    let summary = if input.id.is_none() { format!("Add “{title}”") } else { format!("Change “{title}”") };
    let mut plan = Plan::new(work, (planner, planned), (summary, input.mode), SAVED).await?;
    if let Some(says) = &mut plan.change.says {
        says.push_str(&later);
        // Models get the year wrong, and then tell people the wrong date.
        let now = Timestamp::now();
        if input.start.is_some() && is_over(&plan.planned.details, zone.to_datetime(now)) {
            says.push_str(&format!("\nIt is over already: now it is {}.", clock::written(now, &zone)));
        }
    }
    let attach = Wanted::find(work, &input.attachments).await?;
    if input.mode == Mode::Preview && !attach.is_empty() {
        let why = "A preview can't show attachments. Leave them out, and add them with attach once the event is there";
        return Err(Failure(why.into()));
    }
    Ok(plan.attaching(attach))
}

/// Whether all of it was before now, as clocks show it. What repeats goes on.
fn is_over(event: &EventDetails, now: DateTime) -> bool {
    let ends = match event.when {
        When::Days { last, .. } => last.to_datetime(Time::MAX),
        When::Times { end, .. } => end,
    };
    event.repeat.is_none() && ends < now
}

async fn delete(work: &Work, input: &DeleteInput) -> Result<Plan, Failure> {
    let (planner, zone) = planner(work).await?;
    let planned = planner.delete(input.which.of(input.id), &zone).await?;
    let summary = format!("Delete “{}”", planned.details.title);
    Plan::new(work, (planner, planned), (summary, input.mode), DELETED).await
}

/// The one calendar with this name or id.
async fn called(account: &Account, all: &[Calendar], name: &str) -> Result<Uuid, Failure> {
    let wanted = name.trim().to_lowercase();
    let is_it =
        |calendar: &&Calendar| calendar.details.name.to_lowercase() == wanted || calendar.id.to_string() == wanted;
    let mut fits = all.iter().filter(is_it);
    match (fits.next(), fits.next()) {
        (Some(calendar), None) => Ok(calendar.id),
        (found, _) => {
            let why = if found.is_some() {
                "Several calendars are called"
            } else {
                "No calendar takes events that is called"
            };
            Err(Failure(format!("{why} “{name}”. These take events:\n{}", listed(account, all).await?)))
        }
    }
}

/// One line for each, for the AI.
async fn listed(account: &Account, all: &[Calendar]) -> Result<String, Failure> {
    let names = account.groups.names().await?;
    let line = |one: &Calendar| format!("- “{}” in {}, id {}", one.details.name, names.of(one.audience), one.id);
    Ok(all.iter().map(line).collect::<Vec<_>>().join("\n"))
}

fn blank(calendar: Uuid) -> EventDetails {
    EventDetails {
        calendar,
        title: String::new(),
        when: When::Days { first: Date::default(), last: Date::default() },
        repeat: None,
        location: String::new(),
        notes: String::new(),
        color: None,
        icon: None,
        busy: true,
        status: EventStatus::Confirmed,
        reminders: vec![],
        people: vec![],
        guests: None,
        meeting: None,
    }
}

/// The event with everything that should be different.
fn edited(
    now: EventDetails,
    input: &EventInput,
    calendar: Option<Uuid>,
    people: Option<Vec<Uuid>>,
    zone: &TimeZone,
) -> Result<EventDetails, Failure> {
    let when = when(&now.when, input, zone)?;
    let repeat = match &input.repeat {
        Some(text) => repeat(text, when.start().date(), zone)?,
        None => now.repeat,
    };
    let people = people.map(|ids| {
        let reply = |id| now.people.iter().find(|one| one.person == id).map_or(Reply::Waiting, |one| one.reply);
        ids.into_iter().map(|person| Participant { person, reply: reply(person) }).collect()
    });
    let status = match input.tentative {
        Some(true) => EventStatus::Tentative,
        Some(false) => EventStatus::Confirmed,
        None => now.status,
    };
    Ok(EventDetails {
        calendar: calendar.unwrap_or(now.calendar),
        title: input.title.clone().unwrap_or(now.title),
        when,
        repeat,
        location: input.location.clone().unwrap_or(now.location),
        notes: input.notes.clone().unwrap_or(now.notes),
        status,
        reminders: input.reminders.clone().unwrap_or(now.reminders),
        people: people.unwrap_or(now.people),
        ..now
    })
}

/// A day, or a time on a day.
#[derive(Clone, Copy)]
enum Moment {
    Day(Date),
    Time(DateTime),
}

fn moment(text: &str) -> Result<Moment, Failure> {
    let text = text.trim();
    if let Ok(day) = text.parse::<Date>()
        && !text.contains(':')
    {
        return Ok(Moment::Day(day));
    }
    let wrong = || Failure(format!("“{text}” is no time. Write it like 2026-01-06T16:00, without a time zone"));
    // With a time zone, it would be another time than the clocks show.
    let is_plain = !text.ends_with(['Z', 'z']) && !text.contains(['+', '[']);
    text.parse().ok().filter(|_| is_plain).map(Moment::Time).ok_or_else(wrong)
}

fn when(now: &When, input: &EventInput, zone: &TimeZone) -> Result<When, Failure> {
    if input.start.is_none() && input.end.is_none() && input.time_zone.is_none() {
        return Ok(now.clone());
    }
    let start = input.start.as_deref().map(moment).transpose()?;
    let end = input.end.as_deref().map(moment).transpose()?;
    let start = start.unwrap_or(match now {
        When::Days { first, .. } => Moment::Day(*first),
        When::Times { start, .. } => Moment::Time(*start),
    });
    Ok(match (start, end) {
        (Moment::Day(first), end) => {
            let last = match (end, now) {
                (Some(Moment::Day(last)), _) => last,
                (Some(Moment::Time(_)), _) => {
                    return Err(Failure("The start is a whole day and the end is not".into()));
                }
                (None, When::Days { first: from, last }) => first.checked_add(*last - *from)?,
                (None, When::Times { .. }) => first,
            };
            When::Days { first, last }
        }
        (Moment::Time(start), end) => {
            let (lasts, zones) = match now {
                When::Times { start: from, end, time_zone, end_time_zone } => {
                    (*end - *from, (time_zone.clone(), end_time_zone.clone()))
                }
                When::Days { .. } => (1.hour(), (zone.iana_name().unwrap_or("UTC").to_owned(), None)),
            };
            let end = match end {
                Some(Moment::Time(end)) => end,
                Some(Moment::Day(_)) => return Err(Failure("The end needs a time like the start".into())),
                None => start.checked_add(lasts)?,
            };
            let (time_zone, end_time_zone) = input.time_zone.clone().map_or(zones, |zone| (zone, None));
            When::Times { start, end, time_zone, end_time_zone }
        }
    })
}

fn repeat(text: &str, from: Date, zone: &TimeZone) -> Result<Option<Repeat>, Failure> {
    let text = text.trim();
    if ["no", "none", "never", ""].contains(&text.to_lowercase().as_str()) {
        return Ok(None);
    }
    if text.to_uppercase().contains("FREQ=") {
        return Ok(Some(Repeat::Rule { rule: text.trim_start_matches("RRULE:").to_owned() }));
    }
    let (id, days) = text.split_once(char::is_whitespace).unwrap_or((text, "0"));
    let days = days.trim().trim_end_matches("days").replace(' ', "").parse::<i32>();
    let special = special_days(from, zone).into_iter().find(|special| special.id == id);
    let (Some(special), Ok(days)) = (special, days) else {
        let why = "is neither an iCalendar rule nor a special day. agenda lists those with special_days";
        return Err(Failure(format!("“{text}” {why}")));
    };
    let mut rule = special.rule;
    if days != 0 {
        rule.shifts.push(hub_protocol::calendar::Shift::Days { days });
    }
    Ok(Some(Repeat::Days { days: rule, until: None }))
}

/// Everything about an event, for people who have to say yes and for the AI, so that it need not look again.
async fn in_words(account: &Account, planned: &Planned) -> Result<String, Failure> {
    let EventDetails { title, when, repeat, location, notes, people, guests, status, .. } = &planned.details;
    let known = account.home.home.people().await?;
    let mut lines = vec![title.clone(), time(when, &account.time_zone().await?)];
    lines.extend(repeat.as_ref().map(|repeat| hub_calendar::describe(when, repeat)));
    lines.push(format!("Calendar: {}", planned.calendar.details.name));
    if !location.is_empty() {
        lines.push(format!("Location: {location}"));
    }
    let names: Vec<_> = people
        .iter()
        .filter_map(|one| known.iter().find(|person| person.id == one.person).map(|person| person.name.as_str()))
        .chain(guests.iter().flatten().map(|guest| guest.name.as_str()))
        .collect();
    if !names.is_empty() {
        lines.push(format!("Participants: {}", names.join(", ")));
    }
    if *status == EventStatus::Tentative {
        lines.push("Tentative".into());
    }
    if !notes.is_empty() {
        lines.push(format!("Notes: {notes}"));
    }
    Ok(lines.join("\n"))
}

/// Such as `Tuesday 6 January 2026, 16:00–17:00`.
fn time(when: &When, zone: &str) -> String {
    const DAY: &str = "%A %-d %B %Y";
    match when {
        When::Days { first, last } if first == last => first.strftime(DAY).to_string(),
        When::Days { first, last } => format!("{} – {}", first.strftime(DAY), last.strftime(DAY)),
        When::Times { start, end, time_zone, .. } => {
            let end_format = if start.date() == end.date() { "%H:%M" } else { "%A %-d %B %Y, %H:%M" };
            let there = if time_zone == zone { String::new() } else { format!(" ({time_zone})") };
            format!("{}, {}–{}{there}", start.strftime(DAY), start.strftime("%H:%M"), end.strftime(end_format))
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn input(value: Value) -> EventInput {
        serde_json::from_value(value).unwrap()
    }

    fn at(start: &str, end: &str) -> When {
        let time_zone = "Europe/Oslo".into();
        When::Times { start: start.parse().unwrap(), end: end.parse().unwrap(), time_zone, end_time_zone: None }
    }

    #[test]
    fn it_understands_when_something_is() {
        let zone = TimeZone::get("Europe/Oslo").unwrap();
        let new = blank(Uuid::nil()).when;
        let read = |now: &When, value| when(now, &input(value), &zone).map_err(|failure| failure.0);
        let afternoon = at("2026-01-06T16:00", "2026-01-06T17:00");
        assert_eq!(read(&new, json!({ "start": "2026-01-06T16:00" })), Ok(afternoon.clone()));
        let long = json!({ "start": "2026-01-06T16:00", "end": "2026-01-07T09:30" });
        let long = read(&new, long).unwrap();
        assert_eq!(long, at("2026-01-06T16:00", "2026-01-07T09:30"));
        // It lasts as long as before when it is moved.
        let moved = read(&long, json!({ "start": "2026-01-08T10:00" }));
        assert_eq!(moved, Ok(at("2026-01-08T10:00", "2026-01-09T03:30")));
        let [first, last] = ["2026-02-16", "2026-02-20"].map(|day| day.parse().unwrap());
        assert_eq!(read(&new, json!({ "start": "2026-02-16", "end": "2026-02-20" })), Ok(When::Days { first, last }));
        assert_eq!(read(&afternoon, json!({ "start": "2026-02-16" })), Ok(When::Days { first, last: first }));
        assert_eq!(read(&afternoon, json!({ "title": "Dentist" })), Ok(afternoon.clone()));
        for wrong in ["2026-01-06T16:00Z", "2026-01-06T16:00+01:00", "tomorrow"] {
            assert!(read(&new, json!({ "start": wrong })).unwrap_err().contains("is no time"), "{wrong}");
        }
        assert_eq!(time(&afternoon, "Europe/Oslo"), "Tuesday 6 January 2026, 16:00–17:00");
        assert_eq!(time(&afternoon, "UTC"), "Tuesday 6 January 2026, 16:00–17:00 (Europe/Oslo)");
    }

    #[test]
    fn it_knows_which_contact_is_meant() {
        let contact_of = |name: &str| Contact { name: name.into(), ..Contact::new() };
        let all = ["Maja Strand", "Kari Lund", "Kari Vik"].map(contact_of);
        let found = |name| contact(&all, name).map(|contact| contact.name.as_str());
        assert_eq!((found("maja"), found("Kari Vik "), found("Kari")), (Some("Maja Strand"), Some("Kari Vik"), None));
        assert_eq!((found("Strand"), found("")), (None, None));
    }

    #[test]
    fn it_understands_how_something_repeats() {
        let zone = TimeZone::UTC;
        let from = "2026-01-06".parse().unwrap();
        let read = |text: &str| repeat(text, from, &zone).map_err(|failure| failure.0);
        assert_eq!(read("no"), Ok(None));
        let rule = "FREQ=WEEKLY;BYDAY=TU".to_owned();
        assert_eq!(read(&format!("RRULE:{rule}")), Ok(Some(Repeat::Rule { rule })));
        let when = When::Days { first: from, last: from };
        let words = |text| hub_calendar::describe(&when, &read(text).unwrap().unwrap());
        assert_eq!(words("easter-sunday -10"), "Every year, 10 days before Easter Sunday");
        assert_eq!(words("full-moon"), "Every full moon");
        assert!(read("every tuesday").unwrap_err().contains("neither"));
    }

    #[test]
    fn one_time_or_all_of_them() {
        let which = |value| input(value).which.of(Uuid::nil()).scope;
        assert_eq!(which(json!({})), Scope::All);
        assert_eq!(which(json!({ "occurrence": "2026-01-06T16:00" })), Scope::This);
        let later = json!({ "occurrence": "2026-01-06T16:00", "scope": "this_and_later" });
        assert_eq!(which(later), Scope::ThisAndLater);
    }
}
