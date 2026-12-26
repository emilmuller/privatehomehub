//! Invitations (RFC 5546): a calendar file that asks somebody to come to something, and the one that answers it.

use std::sync::LazyLock;

use calcard::icalendar::{
    ICalendar, ICalendarComponent, ICalendarComponentType, ICalendarEntry, ICalendarMethod, ICalendarParameter,
    ICalendarParameterName, ICalendarParameterValue, ICalendarParticipationStatus, ICalendarProperty as Property,
    ICalendarUserTypes, ICalendarValue,
};
use hub_dates::{describe, expand};
use hub_protocol::{
    calendar::{EventDetails, EventStatus, When},
    mail::{Answer, Guest, Party},
};
use jiff::{Timestamp, ToSpan, civil::DateTime, tz::TimeZone};
use regex_lite::Regex;
use uuid::Uuid;

use super::{Exception, Reader, read, text_of, utc, zones};
use crate::{CalendarError, Result, invalid, store::Row};

const MOST_GUESTS: usize = 200;
/// What repeats for longer than this has no end that anybody waits for.
const FAR: i64 = 3 * 366;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// Somebody asks whether they come, or says what has changed.
    Request,
    /// It does not take place, or not with them.
    Cancel,
    /// Nobody asks.
    Publish,
}

/// What a file invites to.
#[derive(Debug, Clone)]
pub struct Invited {
    pub method: Method,
    /// What every file about the same thing calls it.
    pub uid: String,
    /// Which time it is about, if it repeats and this is only about one of them.
    pub occurrence: Option<String>,
    /// The higher one is the newer one, and after that the later one.
    pub sequence: i32,
    pub stamped_at: Option<Timestamp>,
    pub organizer: Option<Party>,
    pub guests: Vec<Guest>,
    pub details: EventDetails,
    /// Where it takes place on the internet.
    pub link: Option<String>,
    /// How many different events there are in the file.
    pub events: usize,
}

/// Where people meet on the internet. A link to anything else is only in the notes.
static MEETS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"https://(?:meet\.google\.com|teams\.(?:microsoft|live)\.com|(?:[\w-]+\.)?zoom\.us/(?:j|my|w)|[\w-]+\.webex\.com|whereby\.com|meet\.jit\.si|facetime\.apple\.com)/[^\s<>"'\\]+"#,
    )
    .expect("the pattern is right")
});

/// The one of these parts that says the most: the event itself, and not a single time of it.
pub(super) fn main_part(file: &ICalendar) -> Option<&ICalendarComponent> {
    let mut events = file.components.iter().filter(|part| part.component_type == ICalendarComponentType::VEvent);
    let first = events.clone().next();
    events.find(|event| !event.has_property(&Property::RecurrenceId)).or(first)
}

pub(super) fn party(entry: &ICalendarEntry) -> Option<Party> {
    let text = |name| entry.parameter(&name).and_then(ICalendarParameterValue::as_text).map(str::trim);
    // Some programs put something of their own where the address belongs, and the address next to it.
    let address = entry.calendar_address().filter(|address| address.contains('@'));
    let address = address.or_else(|| text(ICalendarParameterName::Email))?.trim().to_lowercase();
    let name = text(ICalendarParameterName::Cn).unwrap_or_default().trim_matches('"');
    let name = if name.eq_ignore_ascii_case(&address) { "" } else { name };
    let name: String = name.chars().filter(|c| !c.is_control()).take(120).collect();
    address.contains('@').then_some(Party::new(name, address))
}

fn guest(entry: &ICalendarEntry) -> Option<Guest> {
    let is_person = !matches!(
        entry.parameter(&ICalendarParameterName::Cutype),
        Some(ICalendarParameterValue::Cutype(ICalendarUserTypes::Room | ICalendarUserTypes::Resource))
    );
    let answer = match entry.parameter(&ICalendarParameterName::Partstat) {
        Some(ICalendarParameterValue::Partstat(status)) => match status {
            ICalendarParticipationStatus::Accepted => Some(Answer::Yes),
            ICalendarParticipationStatus::Tentative => Some(Answer::Maybe),
            ICalendarParticipationStatus::Declined => Some(Answer::No),
            _ => None,
        },
        _ => None,
    };
    party(entry).filter(|_| is_person).map(|party| Guest { party, answer })
}

fn link(event: &ICalendarComponent, details: &EventDetails) -> Option<String> {
    let named = ["X-GOOGLE-CONFERENCE", "X-MICROSOFT-SKYPETEAMSMEETINGURL"].map(|name| Property::Other(name.into()));
    let said = [Property::Conference].into_iter().chain(named).map(|name| text_of(event, &name));
    let place = details.location.trim();
    let place = Some(place.to_owned()).filter(|place| !place.contains(char::is_whitespace));
    let found = said.chain(place).find(|link| link.starts_with("https://"));
    found.or_else(|| MEETS.find(&details.notes).map(|found| found.as_str().trim_end_matches(['.', ',', ')']).into()))
}

/// `None` if the file is about something else, such as what a guest has answered. `home_zone` is for times that do not say
/// where they are.
pub fn invited(text: &str, home_zone: &str) -> Result<Option<Invited>> {
    let Ok(file) = ICalendar::parse(text) else { return invalid("This isn't a calendar file") };
    let whole = file.components.iter().find(|part| part.component_type == ICalendarComponentType::VCalendar);
    let method = whole.and_then(|whole| whole.property(&Property::Method)).and_then(|entry| entry.values.first());
    let mut method = match method {
        None => Method::Publish,
        Some(ICalendarValue::Method(method)) => match method {
            ICalendarMethod::Publish => Method::Publish,
            ICalendarMethod::Request => Method::Request,
            ICalendarMethod::Cancel => Method::Cancel,
            _ => return Ok(None),
        },
        Some(_) => return Ok(None),
    };
    let Some(event) = main_part(&file) else { return Ok(None) };
    let Some(uid) = event.uid().filter(|uid| !uid.is_empty()) else { return Ok(None) };
    let reader = reader(&file, home_zone, Uuid::nil());
    let details = reader.event(event)?.into_iter().next().ok_or(CalendarError::NotFound)?.details();
    // Some programs only say it like that.
    if details.status == EventStatus::Cancelled {
        method = Method::Cancel;
    }
    let organizer = event.property(&Property::Organizer).and_then(party);
    // Nobody would get the answer.
    if method == Method::Request && organizer.is_none() {
        method = Method::Publish;
    }
    let mut uids: Vec<_> =
        file.components.iter().filter(|part| part.component_type.is_event()).map(|e| e.uid()).collect();
    uids.sort_unstable();
    uids.dedup();
    let (sequence, stamped_at) = age(&reader, event);
    Ok(Some(Invited {
        method,
        uid: uid.to_owned(),
        occurrence: occurrence(&reader, event),
        sequence,
        stamped_at,
        guests: event.properties(&Property::Attendee).filter_map(guest).take(MOST_GUESTS).collect(),
        link: link(event, &details),
        organizer,
        details,
        events: uids.len(),
    }))
}

pub(super) fn reader<'a>(file: &'a ICalendar, home_zone: &'a str, person: Uuid) -> Reader<'a> {
    Reader { file, zones: zones(file), home_zone, calendar: Uuid::nil(), person, repeat: None }
}

/// Which of several files about the same thing it is: the higher one is the newer one, and after that the later one.
pub(super) fn age(reader: &Reader, event: &ICalendarComponent) -> (i32, Option<Timestamp>) {
    let stamped_at = event.property(&Property::Dtstamp).and_then(|entry| {
        let stamp = reader.stamps(entry).pop()?;
        super::time_zone(stamp.zone.as_deref()?).ok()?.to_timestamp(stamp.at).ok()
    });
    let number = event.property(&Property::Sequence).and_then(|entry| entry.values.first()?.as_integer());
    (number.and_then(|number| number.try_into().ok()).unwrap_or(0), stamped_at)
}

/// The same for every file about it, in whatever time zone that says it.
pub(super) fn occurrence(reader: &Reader, event: &ICalendarComponent) -> Option<String> {
    let stamp = reader.stamps(event.property(&Property::RecurrenceId)?).pop()?;
    let moment = stamp.zone.and_then(|zone| super::time_zone(&zone).ok()?.to_timestamp(stamp.at).ok());
    Some(moment.map_or_else(|| stamp.at.date().to_string(), |moment| moment.to_string()))
}

impl Invited {
    /// What its event is called in the calendar. Whoever is only invited to some times of something that repeats does not
    /// have the rest, and each of these is something of its own.
    pub fn name(&self) -> String {
        match &self.occurrence {
            Some(occurrence) => format!("{} {occurrence}", self.uid),
            None => self.uid.clone(),
        }
    }

    /// Whether one is newer than the other.
    pub fn age(&self) -> (i32, Option<Timestamp>) {
        (self.sequence, self.stamped_at)
    }

    /// How it repeats, in words.
    pub fn repeats(&self) -> Option<String> {
        self.details.repeat.as_ref().map(|repeat| describe(&self.details.when, repeat))
    }

    /// The next time that it happens, or the last one if it is over, on the clocks of a time zone.
    pub fn next(&self, now: Timestamp, zone: &TimeZone) -> When {
        next(&self.details, now, zone)
    }

    /// When nobody can come any more. `None` if it goes on for years.
    pub fn ends_at(&self, now: Timestamp, zone: &TimeZone) -> Option<Timestamp> {
        ends_at(&self.details, now, zone)
    }
}

/// The next time of an event, or the last one if it is over, on the clocks of a time zone.
pub(crate) fn next(details: &EventDetails, now: Timestamp, zone: &TimeZone) -> When {
    let found = expand(&details.when, details.repeat.as_ref(), now, far(now), zone);
    let next = found.ok().and_then(|found| found.into_iter().find(|one| one.ends_at > now));
    let when = next.map_or_else(|| details.when.clone(), |next| next.when);
    on_clocks_of(&when, zone)
}

/// When an event is over for good. `None` if it goes on for years.
pub(crate) fn ends_at(details: &EventDetails, now: Timestamp, zone: &TimeZone) -> Option<Timestamp> {
    let (when, repeat) = (&details.when, details.repeat.as_ref());
    let begins = expand(when, None, Timestamp::MIN, Timestamp::MAX, zone).ok()?.first()?.starts_at;
    let far = far(now);
    let last = expand(when, repeat, begins, far, zone).ok()?.last()?.ends_at;
    let goes_on = repeat.is_some() && last.duration_since(now).as_hours() > (FAR - 370) * 24;
    (!goes_on).then_some(last)
}

fn far(now: Timestamp) -> Timestamp {
    now.saturating_add((FAR * 24).hours()).unwrap_or(Timestamp::MAX)
}

/// The same time as other clocks show it.
pub fn on_clocks_of(when: &When, zone: &TimeZone) -> When {
    let When::Times { start, end, time_zone, end_time_zone } = when else { return when.clone() };
    let there = |at: DateTime, name: &str| {
        let moment = super::time_zone(name).ok()?.to_timestamp(at).ok()?;
        Some(zone.to_datetime(moment))
    };
    let ends = there(*end, end_time_zone.as_ref().unwrap_or(time_zone));
    match (there(*start, time_zone), ends, zone.iana_name()) {
        (Some(start), Some(end), Some(name)) => When::Times { start, end, time_zone: name.into(), end_time_zone: None },
        _ => when.clone(),
    }
}

/// One time of a series that is in the calendar already, as a file has it: when it would have been, and what it is now
/// if it still takes place.
pub fn one_of(text: &str, person: Uuid, home_zone: &str, series: &Row) -> Result<(DateTime, Option<Row>)> {
    let Ok(file) = ICalendar::parse(text) else { return invalid("This isn't a calendar file") };
    let event = main_part(&file).ok_or(CalendarError::NotFound)?;
    match reader(&file, home_zone, person).exception(event, Some(series))? {
        Exception::Cancelled(original) => Ok((original, None)),
        Exception::Changed(row) => match row.original {
            Some(original) => Ok((original, Some(*row))),
            None => invalid("This isn't about one time of a repeating event"),
        },
    }
}

/// A file for each of the different events in a file, such as the ways there and back.
pub fn each(text: &str) -> Result<Vec<String>> {
    let Ok(file) = ICalendar::parse(text) else { return invalid("This isn't a calendar file") };
    let whole = file.components.iter().find(|part| part.component_type == ICalendarComponentType::VCalendar);
    let whole = whole.ok_or(CalendarError::NotFound)?;
    let events = file.components.iter().filter(|part| part.component_type == ICalendarComponentType::VEvent);
    let mut by_uid: Vec<(&str, Vec<ICalendarComponent>)> = vec![];
    for event in events {
        let Some(uid) = event.uid() else { continue };
        let event = ICalendarComponent { component_ids: vec![], ..event.clone() };
        match by_uid.iter_mut().find(|(known, _)| *known == uid) {
            Some((_, its)) => its.push(event),
            None => by_uid.push((uid, vec![event])),
        }
    }
    let one = |(_, events): (&str, Vec<ICalendarComponent>)| {
        let component_ids = (1..=events.len() as u32).collect();
        let whole = ICalendarComponent { component_ids, ..whole.clone() };
        let mut one = ICalendar { components: [vec![whole], events].concat() };
        one.copy_timezones(&file);
        one.to_string()
    };
    Ok(by_uid.into_iter().map(one).collect())
}

/// The events of a file as they go into a calendar.
pub fn events_in(text: &str, person: Uuid, home_zone: &str) -> Result<Vec<Row>> {
    let file = read(text, Uuid::nil(), person, home_zone)?;
    match file.skipped.into_iter().next() {
        Some(problem) if file.rows.is_empty() => invalid(problem),
        _ => Ok(file.rows),
    }
}

/// The file that tells whoever invited them what somebody says (RFC 5546, 3.2.3).
pub fn answer(text: &str, me: &Party, answer: Answer, words: &str, now: Timestamp) -> Result<String> {
    let Ok(file) = ICalendar::parse(text) else { return invalid("This isn't a calendar file") };
    let asked = main_part(&file).ok_or(CalendarError::NotFound)?;
    let mut whole = ICalendarComponent::new(ICalendarComponentType::VCalendar);
    let text = |value: &str| ICalendarValue::Text(value.into());
    whole.add_property(Property::Version, text("2.0"));
    whole.add_property(Property::Prodid, text("-//Private Home Hub//EN"));
    whole.add_property(Property::Method, ICalendarValue::Method(ICalendarMethod::Reply));
    whole.component_ids = vec![1];

    let mut event = ICalendarComponent::new(ICalendarComponentType::VEvent);
    let same = [
        Property::Uid,
        Property::Sequence,
        Property::RecurrenceId,
        Property::Organizer,
        Property::Dtstart,
        Property::Dtend,
        Property::Duration,
        Property::Summary,
        Property::Location,
    ];
    event.entries.extend(asked.entries.iter().filter(|entry| same.contains(&entry.name)).cloned());
    event.entries.push(utc(Property::Dtstamp, now));
    let status = match answer {
        Answer::Yes => ICalendarParticipationStatus::Accepted,
        Answer::Maybe => ICalendarParticipationStatus::Tentative,
        Answer::No => ICalendarParticipationStatus::Declined,
    };
    // Whoever invited them knows them by this address, and by no other.
    let mut guest =
        ICalendarEntry::new(Property::Attendee).with_value(ICalendarValue::Text(format!("mailto:{}", me.address)));
    if !me.name.is_empty() {
        guest.add_param(ICalendarParameter::cn(me.name.clone()));
    }
    guest.add_param(ICalendarParameter::partstat(status));
    event.entries.push(guest);
    if !words.is_empty() {
        event.add_property(Property::Comment, text(words));
    }
    let mut reply = ICalendar { components: vec![whole, event] };
    reply.copy_timezones(&file);
    Ok(reply.to_string())
}

#[cfg(test)]
mod tests {
    use hub_protocol::calendar::Repeat;
    use jiff::civil::date;

    use super::*;

    const GOOGLE: &str = "BEGIN:VCALENDAR\r\nPRODID:-//Google Inc//Google Calendar 70.9054//EN\r\nVERSION:2.0\r\n\
        CALSCALE:GREGORIAN\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nDTSTART:20270121T170000Z\r\nDTEND:20270121T183000Z\r\n\
        DTSTAMP:20270102T100000Z\r\nORGANIZER;CN=Kari Holm:mailto:Kari@Holm.example\r\nUID:abc@google.com\r\n\
        ATTENDEE;CUTYPE=INDIVIDUAL;ROLE=REQ-PARTICIPANT;PARTSTAT=ACCEPTED;RSVP=TRUE;CN=Kari Holm:mailto:kari@holm.example\r\n\
        ATTENDEE;CUTYPE=INDIVIDUAL;ROLE=REQ-PARTICIPANT;PARTSTAT=NEEDS-ACTION;RSVP=\r\n TRUE;CN=bob@bergs.example;X-NUM-GUESTS=0:mailto:bob@bergs.example\r\n\
        ATTENDEE;CUTYPE=RESOURCE;PARTSTAT=ACCEPTED;CN=Room 4:mailto:room4@holm.example\r\n\
        X-GOOGLE-CONFERENCE:https://meet.google.com/abc-defg-hij\r\nDESCRIPTION:About the boat\r\nLOCATION:At the\r\n  harbour\r\n\
        SEQUENCE:2\r\nSTATUS:CONFIRMED\r\nSUMMARY:The boat\r\nTRANSP:OPAQUE\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    const OUTLOOK: &str = "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nVERSION:2.0\r\nBEGIN:VTIMEZONE\r\n\
        TZID:W. Europe Standard Time\r\nBEGIN:STANDARD\r\nDTSTART:16010101T030000\r\nTZOFFSETFROM:+0200\r\nTZOFFSETTO:+0100\r\n\
        RRULE:FREQ=YEARLY;INTERVAL=1;BYDAY=-1SU;BYMONTH=10\r\nEND:STANDARD\r\nBEGIN:DAYLIGHT\r\nDTSTART:16010101T020000\r\n\
        TZOFFSETFROM:+0100\r\nTZOFFSETTO:+0200\r\nRRULE:FREQ=YEARLY;INTERVAL=1;BYDAY=-1SU;BYMONTH=3\r\nEND:DAYLIGHT\r\nEND:VTIMEZONE\r\n\
        BEGIN:VEVENT\r\nORGANIZER;CN=Erik:mailto:erik@lund.example\r\nATTENDEE;PARTSTAT=NEEDS-ACTION;CN=Bob:mailto:bob@bergs.example\r\n\
        DESCRIPTION:Join: https://teams.microsoft.com/l/meetup-join/19%3a.\\nBye\r\nUID:040000008200E0\r\nSUMMARY:Board\r\n\
        DTSTART;TZID=W. Europe Standard Time:20270104T090000\r\nDTEND;TZID=W. Europe Standard Time:20270104T100000\r\n\
        RRULE:FREQ=WEEKLY;COUNT=4\r\nDTSTAMP:20270102T100000Z\r\nSEQUENCE:0\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    fn at(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    #[test]
    fn invitations_of_others_are_understood() {
        let invited = invited(GOOGLE, "Europe/Oslo").unwrap().unwrap();
        assert_eq!((invited.method, invited.uid.as_str(), invited.sequence), (Method::Request, "abc@google.com", 2));
        let kari = Party::new("Kari Holm", "kari@holm.example");
        assert_eq!(invited.organizer.as_ref(), Some(&kari));
        let bob = Party::new("", "bob@bergs.example");
        // A room is nobody.
        let guests = [Guest { party: kari, answer: Some(Answer::Yes) }, Guest { party: bob, answer: None }];
        assert_eq!(invited.guests, guests);
        assert_eq!((invited.details.title.as_str(), invited.details.location.as_str()), ("The boat", "At the harbour"));
        assert_eq!(invited.link.as_deref(), Some("https://meet.google.com/abc-defg-hij"));
        let oslo = TimeZone::get("Europe/Oslo").unwrap();
        let When::Times { start, end, .. } = invited.next(at("2027-01-03T00:00:00Z"), &oslo) else { panic!() };
        let day = date(2027, 1, 21);
        assert_eq!((start, end), (day.at(18, 0, 0, 0), day.at(19, 30, 0, 0)));
        assert_eq!(invited.ends_at(at("2027-01-03T00:00:00Z"), &oslo), Some(at("2027-01-21T18:30:00Z")));
    }

    #[test]
    fn something_that_repeats_has_a_next_time_and_an_end() {
        let invited = invited(OUTLOOK, "Europe/Oslo").unwrap().unwrap();
        assert!(matches!(invited.details.repeat, Some(Repeat::Rule { .. })), "{:?}", invited.details.repeat);
        assert_eq!(invited.link.as_deref(), Some("https://teams.microsoft.com/l/meetup-join/19%3a"));
        let new_york = TimeZone::get("America/New_York").unwrap();
        let now = at("2027-01-05T00:00:00Z");
        assert_eq!(invited.next(now, &new_york).start(), date(2027, 1, 11).at(3, 0, 0, 0));
        assert_eq!(invited.ends_at(now, &new_york), Some(at("2027-01-25T09:00:00Z")));
        let forever = super::invited(&OUTLOOK.replace(";COUNT=4", ""), "Europe/Oslo").unwrap().unwrap();
        assert_eq!(forever.ends_at(now, &new_york), None);
        let long_ago = super::invited(&OUTLOOK.replace("2027010", "2017010"), "Europe/Oslo").unwrap().unwrap();
        assert_eq!(long_ago.ends_at(now, &new_york), Some(at("2017-01-25T09:00:00Z")));
    }

    #[test]
    fn an_answer_says_what_it_is_about() {
        let me = Party::new("Bob Berg", "bob@bergs.example");
        let text = answer(OUTLOOK, &me, Answer::Maybe, "Only the first half", at("2027-01-03T12:00:00Z")).unwrap();
        for line in [
            "METHOD:REPLY",
            "UID:040000008200E0",
            "SEQUENCE:0",
            "DTSTAMP:20270103T120000Z",
            "PARTSTAT=TENTATIVE",
            "mailto:bob@bergs.example",
            "mailto:erik@lund.example",
            "COMMENT:Only the first half",
            "BEGIN:VTIMEZONE",
        ] {
            assert!(text.replace("\r\n ", "").contains(line), "{line} is not in\n{text}");
        }
        assert_eq!(text.matches("ATTENDEE").count(), 1, "nobody else is their business");
        // Whoever gets it does not take it for an invitation.
        assert!(invited(&text, "Europe/Oslo").unwrap().is_none());
    }

    #[test]
    fn a_booking_asks_nobody() {
        let file = GOOGLE.replace("METHOD:REQUEST\r\n", "");
        assert_eq!(invited(&file, "UTC").unwrap().unwrap().method, Method::Publish);
        let nobody = GOOGLE.replace("ORGANIZER;CN=Kari Holm:mailto:Kari@Holm.example\r\n", "");
        assert_eq!(invited(&nobody, "UTC").unwrap().unwrap().method, Method::Publish);
        let gone = GOOGLE.replace("METHOD:REQUEST", "METHOD:CANCEL");
        assert_eq!(invited(&gone, "UTC").unwrap().unwrap().method, Method::Cancel);
        assert!(invited("Hello", "UTC").is_err());
    }

    #[test]
    fn a_file_with_several_events_can_be_taken_apart() {
        let event = |text: &str| {
            let begins = text.find("BEGIN:VEVENT").unwrap();
            text[begins..text.find("END:VCALENDAR").unwrap()].to_owned()
        };
        let both = OUTLOOK.replace("END:VCALENDAR", &format!("{}END:VCALENDAR", event(GOOGLE)));
        assert_eq!(invited(&both, "UTC").unwrap().unwrap().events, 2);
        let read = |file: &String| invited(file, "UTC").unwrap().unwrap();
        let files = each(&both).unwrap();
        let [board, boat] = files.iter().map(read).collect::<Vec<_>>().try_into().unwrap();
        assert_eq!((board.details.title.as_str(), board.events), ("Board", 1));
        assert_eq!((boat.details.title.as_str(), boat.events), ("The boat", 1));
        // Each still knows what its time zone is.
        assert_eq!(board.details.when, invited(OUTLOOK, "UTC").unwrap().unwrap().details.when);
        assert!(files[0].contains("BEGIN:VTIMEZONE"));
    }
}
