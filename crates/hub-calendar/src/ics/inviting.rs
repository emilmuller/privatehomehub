//! The files with which the person invites others (RFC 5546), and those that come back.

use calcard::icalendar::{
    ICalendar, ICalendarComponentType, ICalendarEntry, ICalendarMethod, ICalendarParameter, ICalendarParameterName,
    ICalendarParameterValue, ICalendarParticipationRole, ICalendarParticipationStatus, ICalendarProperty as Property,
    ICalendarValue,
};
use hub_protocol::{
    calendar::When,
    mail::{Answer, Guest, Party},
};
use jiff::{Timestamp, tz::TimeZone};
use uuid::Uuid;

use super::{
    build,
    invited::{age, main_part, occurrence, party, reader},
    text_of, utc,
};
use crate::{CalendarError, Result, invalid, store::Row};

/// What stands on the outside of an invitation.
pub struct Letter<'a> {
    /// Whoever invites. The answers go to this address.
    pub from: &'a Party,
    pub guests: &'a [Guest],
    /// The higher one is the newer one.
    pub sequence: i32,
    pub is_cancelled: bool,
    pub at: Timestamp,
}

fn person(name: Property, party: &Party) -> ICalendarEntry {
    let entry = ICalendarEntry::new(name).with_value(ICalendarValue::Text(format!("mailto:{}", party.address)));
    if party.name.is_empty() { entry } else { entry.with_param(ICalendarParameter::cn(party.name.clone())) }
}

/// The file that asks guests to come, or says that nothing comes of it. All `rows` are about the same event.
/// They can join on the internet with the `link`.
pub fn invite(rows: &[Row], link: Option<&str>, letter: &Letter, zone: &TimeZone) -> Result<String> {
    let mut file = build("", rows, zone)?;
    let method = if letter.is_cancelled { ICalendarMethod::Cancel } else { ICalendarMethod::Request };
    file.components[0].add_property(Property::Method, ICalendarValue::Method(method));
    let status = |answer: Option<Answer>| match answer {
        None => ICalendarParticipationStatus::NeedsAction,
        Some(Answer::Yes) => ICalendarParticipationStatus::Accepted,
        Some(Answer::Maybe) => ICalendarParticipationStatus::Tentative,
        Some(Answer::No) => ICalendarParticipationStatus::Declined,
    };
    for event in file.components.iter_mut().filter(|part| part.component_type == ICalendarComponentType::VEvent) {
        event.entries.retain(|entry| entry.name != Property::Dtstamp);
        event.entries.push(utc(Property::Dtstamp, letter.at));
        event.add_property(Property::Sequence, ICalendarValue::Integer(letter.sequence.into()));
        event.entries.push(person(Property::Organizer, letter.from));
        let host = Guest { party: letter.from.clone(), answer: Some(Answer::Yes) };
        for guest in std::iter::once(&host).chain(letter.guests) {
            let mut entry = person(Property::Attendee, &guest.party);
            entry.add_param(ICalendarParameter::role(ICalendarParticipationRole::ReqParticipant));
            entry.add_param(ICalendarParameter::partstat(status(guest.answer)));
            if guest.answer.is_none() && !letter.is_cancelled {
                entry.add_param(ICalendarParameter::rsvp(true));
            }
            event.entries.push(entry);
        }
        if let Some(link) = link {
            event.add_property(Property::Url, ICalendarValue::Text(link.into()));
            // Programs that know video calls show a button for it.
            event.add_property(Property::Other("X-GOOGLE-CONFERENCE".into()), ICalendarValue::Text(link.into()));
        }
    }
    file.add_missing_timezones();
    Ok(file.to_string())
}

/// What a guest says to an invitation.
#[derive(Debug, Clone, PartialEq)]
pub struct Replied {
    /// What every file about the same thing calls it.
    pub uid: String,
    /// Which time it is about, if it repeats and this is only about one of them.
    pub occurrence: Option<String>,
    /// To which invitation they answer. Not every program says so.
    pub sequence: i32,
    pub stamped_at: Option<Timestamp>,
    pub guest: Party,
    /// None if they only suggest another time.
    pub answer: Option<Answer>,
    pub words: String,
    pub title: String,
    /// When it is, or when they would like it to be.
    pub when: When,
    pub suggests: bool,
}

/// `None` if the file is no answer. `home_zone` is for times that do not say where they are.
pub fn replied(text: &str, home_zone: &str) -> Result<Option<Replied>> {
    let Ok(file) = ICalendar::parse(text) else { return invalid("This isn't a calendar file") };
    let whole = file.components.iter().find(|part| part.component_type == ICalendarComponentType::VCalendar);
    let method = whole.and_then(|whole| whole.property(&Property::Method)).and_then(|entry| entry.values.first());
    let suggests = match method {
        Some(ICalendarValue::Method(ICalendarMethod::Reply)) => false,
        Some(ICalendarValue::Method(ICalendarMethod::Counter)) => true,
        _ => return Ok(None),
    };
    let Some(event) = main_part(&file) else { return Ok(None) };
    let Some(uid) = event.uid().filter(|uid| !uid.is_empty()) else { return Ok(None) };
    // Only whoever answers is in it. Those who suggest another time repeat the others as well, but have an answer themselves.
    let mut guests = event.properties(&Property::Attendee).filter(|entry| party(entry).is_some());
    let guest = match suggests {
        false => guests.next(),
        true => {
            let all: Vec<_> = guests.collect();
            let has_said = |entry: &&&ICalendarEntry| answer_in(entry).is_some();
            all.iter().find(has_said).or(all.first()).copied()
        }
    };
    let Some((entry, guest)) = guest.and_then(|entry| Some((entry, party(entry)?))) else { return Ok(None) };
    let answer = answer_in(entry);
    if answer.is_none() && !suggests {
        return Ok(None);
    }
    let reader = reader(&file, home_zone, Uuid::nil());
    // Some programs leave out when it is.
    let details = reader.event(event).ok().and_then(|rows| Some(rows.into_iter().next()?.details()));
    let Some(details) = details else { return Err(CalendarError::NotFound) };
    let (sequence, stamped_at) = age(&reader, event);
    Ok(Some(Replied {
        uid: uid.to_owned(),
        occurrence: occurrence(&reader, event),
        sequence,
        stamped_at,
        guest,
        answer,
        words: text_of(event, &Property::Comment).trim().chars().take(2000).collect(),
        title: details.title,
        when: details.when,
        suggests,
    }))
}

fn answer_in(entry: &ICalendarEntry) -> Option<Answer> {
    match entry.parameter(&ICalendarParameterName::Partstat) {
        Some(ICalendarParameterValue::Partstat(status)) => match status {
            ICalendarParticipationStatus::Accepted => Some(Answer::Yes),
            ICalendarParticipationStatus::Tentative => Some(Answer::Maybe),
            ICalendarParticipationStatus::Declined => Some(Answer::No),
            _ => None,
        },
        _ => None,
    }
}
