//! Changes a calendar file that somebody else wrote without losing what the hub knows nothing about, such as who is
//! invited, the link to a video call, or files that are attached.

use std::collections::HashMap;

use calcard::icalendar::{
    ICalendar, ICalendarComponent, ICalendarComponentType, ICalendarEntry, ICalendarProperty as Property,
    ICalendarValue,
};
use jiff::{civil::DateTime, tz::TimeZone};
use uuid::Uuid;

use super::{OUR_REPEAT, build, read};
use crate::{Result, invalid, items::checked, store::Row};

/// What can be different about an event, as far as files can say it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Aspect {
    Title,
    Place,
    Notes,
    Status,
    Busy,
    Reminders,
    /// When it is and how it repeats.
    Time,
}

/// What differs between two versions of an event.
pub fn differences(one: &Row, other: &Row) -> Vec<Aspect> {
    let time = |row: &Row| {
        let mut skipped = row.skipped.clone();
        skipped.sort_unstable();
        (row.starts, row.ends, row.time_zone.clone(), row.end_time_zone.clone(), row.repeat.clone(), skipped)
    };
    let reminders = |row: &Row| {
        let mut reminders = row.reminders.clone();
        reminders.sort_unstable();
        reminders
    };
    let all = [
        (Aspect::Title, one.title != other.title),
        (Aspect::Place, one.location != other.location),
        (Aspect::Notes, one.notes != other.notes),
        (Aspect::Status, one.status != other.status),
        (Aspect::Busy, one.busy != other.busy),
        (Aspect::Reminders, reminders(one) != reminders(other)),
        (Aspect::Time, time(one) != time(other)),
    ];
    all.into_iter().filter(|(_, differs)| *differs).map(|(aspect, _)| aspect).collect()
}

impl Aspect {
    /// Which lines of a file are about it.
    fn is_said_by(self, name: &Property) -> bool {
        let is = |other: &str| matches!(name, Property::Other(name) if name.eq_ignore_ascii_case(other));
        match self {
            Self::Title => *name == Property::Summary,
            // Where it is on a map would be wrong now.
            Self::Place => {
                matches!(name, Property::Location | Property::Geo) || is("X-APPLE-STRUCTURED-LOCATION")
            }
            Self::Notes => *name == Property::Description || is("X-ALT-DESC"),
            Self::Status => *name == Property::Status,
            Self::Busy => *name == Property::Transp || is("X-MICROSOFT-CDO-BUSYSTATUS"),
            // These are parts of their own.
            Self::Reminders => false,
            Self::Time => {
                matches!(
                    name,
                    Property::Dtstart
                        | Property::Dtend
                        | Property::Duration
                        | Property::Rrule
                        | Property::Rdate
                        | Property::Exdate
                ) || is(OUR_REPEAT)
                    || is("X-MICROSOFT-CDO-ALLDAYEVENT")
            }
        }
    }
}

/// A part of a file with everything in it.
#[derive(Clone)]
struct Part {
    component: ICalendarComponent,
    parts: Vec<Part>,
}

impl Part {
    fn take(file: &ICalendar, id: usize) -> Self {
        let component = file.components[id].clone();
        let parts = component.component_ids.iter().filter(|id| (**id as usize) < file.components.len());
        Self { parts: parts.map(|id| Self::take(file, *id as usize)).collect(), component }
    }

    fn put(mut self, into: &mut Vec<ICalendarComponent>) -> u32 {
        let id = into.len();
        self.component.component_ids.clear();
        into.push(self.component);
        let parts: Vec<u32> = self.parts.into_iter().map(|part| part.put(into)).collect();
        into[id].component_ids = parts;
        id as u32
    }

    /// Takes over some aspects of an event from another part.
    fn follow(&mut self, other: &Part, aspects: &[Aspect]) {
        let is_meant = |entry: &ICalendarEntry| aspects.iter().any(|aspect| aspect.is_said_by(&entry.name));
        self.component.entries.retain(|entry| !is_meant(entry));
        self.component.entries.extend(other.component.entries.iter().filter(|entry| is_meant(entry)).cloned());
        if aspects.contains(&Aspect::Reminders) {
            // Ones at a fixed moment are not shown here, so nobody can have meant to take them away.
            self.parts.retain(|part| !is_reminder(part));
            self.parts.extend(other.parts.iter().filter(|part| is_reminder(part)).cloned());
        }
        for name in [Property::Dtstamp, Property::LastModified] {
            self.component.entries.retain(|entry| entry.name != name);
        }
        let stamp = other.component.entries.iter().filter(|entry| entry.name == Property::Dtstamp);
        self.component.entries.extend(stamp.cloned());
        if aspects.contains(&Aspect::Time) {
            let before = self.component.property(&Property::Sequence).and_then(|entry| entry.values.first()?.as_integer());
            self.component.entries.retain(|entry| entry.name != Property::Sequence);
            self.component.add_sequence(before.unwrap_or(0) + 1);
        }
    }
}

fn is_reminder(part: &Part) -> bool {
    part.component.component_type == ICalendarComponentType::VAlarm
        && part
            .component
            .property(&Property::Trigger)
            .is_some_and(|trigger| matches!(trigger.values.first(), Some(ICalendarValue::Duration(_))))
}

pub struct Revised {
    /// `None` if the file says all of it already.
    pub text: Option<String>,
    /// The events that are left in it, in the order they are read from it.
    pub events: Vec<Uuid>,
    /// The ones that need a file of their own from now on: they were in a list of dates that is none any more.
    pub alone: Vec<Uuid>,
}

/// Makes a file say what `rows` do. `events` are the ones that were read from it, in that order. The ones without a
/// row are gone. At least one has to be left.
pub fn revise(text: &str, events: &[Uuid], rows: &[Row], home_zone: &str, viewer: &TimeZone) -> Result<Revised> {
    let Ok(file) = ICalendar::parse(text) else { return invalid("This is not a calendar file") };
    let said = read(text, Uuid::nil(), Uuid::nil(), home_zone)?;
    let row = |id: &Uuid| rows.iter().find(|row| row.id == *id);
    let fresh = build("", rows, viewer)?;
    let fresh_ids = fresh.components.first().map(|root| root.component_ids.clone()).unwrap_or_default();
    let fresh_part = |id: Uuid| {
        let index = rows.iter().position(|row| row.id == id).expect("one of the rows");
        Part::take(&fresh, fresh_ids[index] as usize)
    };

    // What becomes of each part that is about an event.
    enum Fate {
        Goes,
        Becomes(Box<Part>),
    }
    let mut fates: HashMap<usize, Fate> = HashMap::new();
    let mut added: Vec<Part> = vec![];
    let (mut left, mut alone) = (vec![], vec![]);

    let mut standing: Vec<(usize, Vec<(Row, Option<Uuid>)>)> = vec![];
    let mut number = 0;
    let mut replaced: Vec<(usize, DateTime, Uuid, Row)> = vec![];
    for (read, part) in said.rows.into_iter().zip(said.parts) {
        if let (Some(series), Some(original)) = (read.series_id, read.original) {
            replaced.push((part, original, series, checked(read)?));
            continue;
        }
        let id = events.get(number).copied();
        number += 1;
        match standing.last_mut() {
            Some((last, rows)) if *last == part => rows.push((checked(read)?, id)),
            _ => standing.push((part, vec![(checked(read)?, id)])),
        }
    }
    for (part, listed) in standing {
        let still = |(_, id): &(Row, Option<Uuid>)| id.as_ref().and_then(row);
        let is_same = listed.iter().all(|one| still(one).is_some_and(|now| differences(&one.0, now).is_empty()));
        let ids: Vec<Uuid> = listed.iter().filter_map(|one| still(one).map(|row| row.id)).collect();
        // The series that changed occurrences in this file belong to.
        let read_as = listed[0].0.id;
        let master = still(&listed[0]);
        if is_same {
            left.extend(ids);
        } else {
            let Some(first) = ids.first().copied() else {
                fates.insert(part, Fate::Goes);
                fates.extend(replaced.iter().filter(|other| other.2 == read_as).map(|other| (other.0, Fate::Goes)));
                continue;
            };
            let now = row(&first).expect("it was just found");
            let was = &listed.iter().find(|(_, id)| *id == Some(first)).expect("it is one of them").0;
            let mut aspects = differences(was, now);
            if listed.len() > 1 && !aspects.contains(&Aspect::Time) {
                aspects.push(Aspect::Time);
            }
            let mut changed = Part::take(&file, part);
            changed.follow(&fresh_part(first), &aspects);
            fates.insert(part, Fate::Becomes(Box::new(changed)));
            left.push(first);
            alone.extend(ids.into_iter().skip(1));
        }

        let Some(master) = master else { continue };
        let now: Vec<&Row> = rows.iter().filter(|row| row.series_id == Some(master.id)).collect();
        let was: Vec<_> = replaced.iter().filter(|other| other.2 == read_as).collect();
        for (part, original, _, read) in &was {
            match now.iter().find(|row| row.original == Some(*original)) {
                Some(row) => {
                    let aspects = differences(read, row);
                    if !aspects.is_empty() {
                        let mut changed = Part::take(&file, *part);
                        changed.follow(&fresh_part(row.id), &aspects);
                        fates.insert(*part, Fate::Becomes(Box::new(changed)));
                    }
                }
                None => {
                    fates.insert(*part, Fate::Goes);
                }
            }
        }
        for row in now.iter().filter(|row| !was.iter().any(|(_, original, ..)| row.original == Some(*original))) {
            // Begins as a copy, so that whoever is invited to all of them is invited to this one too.
            let mut copy = Part::take(&file, part);
            let mut aspects = differences(&listed[0].0, row);
            if !aspects.contains(&Aspect::Time) {
                aspects.push(Aspect::Time);
            }
            let fresh = fresh_part(row.id);
            copy.follow(&fresh, &aspects);
            let which = fresh.component.entries.iter().filter(|entry| entry.name == Property::RecurrenceId);
            copy.component.entries.extend(which.cloned());
            added.push(copy);
        }
        // An occurrence that was cancelled takes place after all.
        for (part, start) in &said.cancelled {
            if !master.skipped.contains(start) && listed[0].0.skipped.contains(start) {
                fates.insert(*part, Fate::Goes);
            }
        }
    }
    if fates.is_empty() && added.is_empty() {
        return Ok(Revised { text: None, events: left, alone });
    }
    let mut root = Part { component: file.components[0].clone(), parts: vec![] };
    for id in &file.components[0].component_ids {
        match fates.remove(&(*id as usize)) {
            None => root.parts.push(Part::take(&file, *id as usize)),
            Some(Fate::Becomes(part)) => root.parts.push(*part),
            Some(Fate::Goes) => {}
        }
    }
    root.parts.extend(added);
    let mut components = vec![];
    root.put(&mut components);
    let mut file = ICalendar { components };
    file.add_missing_timezones();
    Ok(Revised { text: Some(file.to_string()), events: left, alone })
}

#[cfg(test)]
mod tests {
    use hub_protocol::calendar::Repeat;
    use jiff::civil::date;

    use super::*;

    const ZONE: &str = "Europe/Copenhagen";

    const MEETING: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Apple Inc.//macOS 27//EN\r\nBEGIN:VTIMEZONE\r\n\
        TZID:Europe/Copenhagen\r\nBEGIN:STANDARD\r\nDTSTART:19701025T030000\r\nTZOFFSETFROM:+0200\r\nTZOFFSETTO:+0100\r\n\
        END:STANDARD\r\nEND:VTIMEZONE\r\nBEGIN:VEVENT\r\nUID:m1\r\nSUMMARY:Choir\r\nSEQUENCE:3\r\n\
        DTSTART;TZID=Europe/Copenhagen:20270504T180000\r\nDURATION:PT1H\r\nRRULE:FREQ=WEEKLY\r\n\
        ORGANIZER;CN=Ida:mailto:ida@example.com\r\nATTENDEE;PARTSTAT=ACCEPTED;CN=Bo:mailto:bo@example.com\r\n\
        CONFERENCE;FEATURE=VIDEO;VALUE=URI:https://meet.example/abc\r\nX-APPLE-TRAVEL-ADVISORY-BEHAVIOR:AUTOMATIC\r\n\
        BEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT15M\r\nX-WR-ALARMUID:q\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    fn rows(text: &str) -> Vec<Row> {
        read(text, Uuid::nil(), Uuid::nil(), ZONE).unwrap().rows
    }

    fn revised(text: &str, events: &[Uuid], rows: &[Row]) -> Revised {
        revise(text, events, rows, ZONE, &TimeZone::get(ZONE).unwrap()).unwrap()
    }

    /// Without the way long lines are broken.
    fn lines(text: &str) -> Vec<String> {
        text.replace("\r\n ", "").lines().map(str::to_owned).collect()
    }

    #[test]
    fn only_says_differently_what_is_different() {
        let mut choir = rows(MEETING);
        let id = [choir[0].id];
        // What only the hub knows is nobody else's business.
        choir[0].color = Some("#D9578C".into());
        assert!(revised(MEETING, &id, &choir).text.is_none());

        choir[0].title = "Choir, with guests".into();
        let text = revised(MEETING, &id, &choir).text.unwrap();
        let (before, after) = (lines(MEETING), lines(&text));
        let new: Vec<_> = after.iter().filter(|line| !before.contains(line) && !line.starts_with("DTSTAMP")).collect();
        assert_eq!(new, ["SUMMARY:Choir\\, with guests"]);
        assert_eq!(before.iter().filter(|line| !after.contains(line)).collect::<Vec<_>>(), ["SUMMARY:Choir"]);
    }

    #[test]
    fn one_occurrence_changes_and_everybody_stays_invited() {
        let mut choir = rows(MEETING);
        let id = [choir[0].id];
        let later = date(2027, 5, 11).at(20, 0, 0, 0);
        choir.push(Row {
            id: Uuid::now_v7(),
            repeat: None,
            series_id: Some(id[0]),
            original: Some(date(2027, 5, 11).at(18, 0, 0, 0)),
            starts: later,
            ends: date(2027, 5, 11).at(21, 0, 0, 0),
            ..choir[0].clone()
        });
        choir[0].skipped.push(date(2027, 5, 18).at(18, 0, 0, 0));
        let text = revised(MEETING, &id, &choir).text.unwrap();
        assert_eq!(text.matches("bo@example.com").count(), 2);
        assert_eq!((text.matches("RRULE").count(), text.matches("BEGIN:VTIMEZONE").count()), (1, 1));
        let again = rows(&text);
        assert_eq!((again[1].starts, again[1].original), (later, choir[1].original));
        assert_eq!(again[0].skipped, choir[0].skipped);
        assert!(lines(&text).contains(&"SEQUENCE:4".into()));

        // And back again: what is read has other ids, the rest is the same.
        let read_again = [again[0].id];
        assert!(revised(&text, &read_again, &again).text.is_none());
        let text = revised(&text, &read_again, &again[..1]).text.unwrap();
        assert_eq!(rows(&text).len(), 1);
    }

    #[test]
    fn events_in_a_list_of_dates_part_ways() {
        let list = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:d\r\nSUMMARY:Bins\r\nDTSTART;VALUE=DATE:20270504\r\n\
            RDATE;VALUE=DATE:20270509,20270521\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let mut bins = rows(list);
        let ids: Vec<Uuid> = bins.iter().map(|row| row.id).collect();
        assert_eq!(ids.len(), 3);
        bins.remove(0);
        bins[1].title = "Bins and paper".into();
        let revised = revised(list, &ids, &bins);
        assert_eq!((&revised.events[..], &revised.alone[..]), (&ids[1..2], &ids[2..]));
        let [left] = &rows(&revised.text.unwrap())[..] else { panic!() };
        assert_eq!((left.starts.date(), left.repeat.is_none()), (date(2027, 5, 9), true));
        assert!(!matches!(left.repeat, Some(Repeat::Days { .. })));
    }
}
