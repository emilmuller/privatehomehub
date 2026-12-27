//! Calendar files (RFC 5545), as Google, Apple and Outlook write and read them.

pub mod invited;
pub mod inviting;
mod revise;

use std::collections::HashMap;

use calcard::{
    common::PartialDateTime,
    icalendar::{
        ICalendar, ICalendarComponent, ICalendarComponentType, ICalendarEntry, ICalendarParameter,
        ICalendarParameterName, ICalendarProperty, ICalendarStatus, ICalendarTransparency, ICalendarValue,
        ICalendarValueType, Uri,
    },
};
use hub_dates::{rule_days, tidy_rule, time_zone};
use hub_protocol::{
    attachments::Attachable,
    calendar::{EventDetails, EventStatus, Repeat, When},
};
use jiff::{
    Timestamp, ToSpan,
    civil::{Date, DateTime, Time},
    tz::TimeZone,
};
use uuid::Uuid;

pub use revise::{Aspect, differences, revise};

use crate::{CalendarError, Result, invalid, store::Row};

/// Holds a repeat that iCalendar has no words for, so that a file can come back unchanged. Other programs see dates.
const OUR_REPEAT: &str = "X-PRIVATEHOMEHUB-REPEAT";

/// How far ahead such dates are written.
const YEARS_OF_DATES: i32 = 10;

const MOST_EVENTS: usize = 50_000;

pub struct File {
    /// What it calls itself.
    pub name: Option<String>,
    pub rows: Vec<Row>,
    /// Which part of the file each row is from.
    pub parts: Vec<usize>,
    /// The parts that only say that an occurrence does not take place, and which one.
    pub cancelled: Vec<(usize, DateTime)>,
    /// What is attached to the rows that have something, by their ids.
    pub attached: HashMap<Uuid, Vec<Attachable>>,
    pub skipped: Vec<String>,
}

/// Something in a calendar file that has a time.
#[derive(Clone)]
struct Stamp {
    at: DateTime,
    /// None for whole days.
    zone: Option<String>,
}

/// `home_zone` is for times that do not say where they are.
pub fn read(text: &str, calendar: Uuid, person: Uuid, home_zone: &str) -> Result<File> {
    read_again(text, calendar, person, home_zone, None)
}

/// Reads an event that another program got from here and sends back. `repeat` is how it repeated: programs that do not
/// understand that only send the dates it was turned into.
pub fn read_again(text: &str, calendar: Uuid, person: Uuid, home_zone: &str, repeat: Option<&Repeat>) -> Result<File> {
    time_zone(home_zone)?;
    let Ok(file) = ICalendar::parse(text) else {
        return invalid("This isn't a calendar file");
    };
    let events = file.components.iter().enumerate();
    let events: Vec<_> = events.filter(|(_, part)| part.component_type == ICalendarComponentType::VEvent).collect();
    if events.len() > MOST_EVENTS {
        return invalid("This calendar file is too large");
    }
    let reader = Reader { file: &file, zones: zones(&file), home_zone, calendar, person, repeat };
    let mut result = File {
        name: name(&file),
        rows: vec![],
        parts: vec![],
        cancelled: vec![],
        attached: HashMap::new(),
        skipped: vec![],
    };
    let is_exception =
        |(_, event): &&(usize, &ICalendarComponent)| event.has_property(&ICalendarProperty::RecurrenceId);

    let mut series: HashMap<&str, usize> = HashMap::new();
    for (part, event) in events.iter().filter(|event| !is_exception(event)) {
        match reader.event(event) {
            Ok(rows) => {
                if let (Some(uid), [row]) = (event.uid(), rows.as_slice())
                    && row.repeat.is_some()
                {
                    series.insert(uid, result.rows.len());
                }
                result.parts.extend(rows.iter().map(|_| *part));
                result.rows.extend(rows);
            }
            Err(error) => result.skipped.push(format!("{}: {error}", title(event))),
        }
    }
    // Changed occurrences can come before the event they belong to, so they are a second round.
    for (part, event) in events.iter().filter(is_exception) {
        let master = event.uid().and_then(|uid| series.get(uid)).copied();
        match reader.exception(event, master.map(|index| &result.rows[index])) {
            Ok(Exception::Changed(row)) => {
                result.parts.push(*part);
                result.rows.push(*row);
            }
            Ok(Exception::Cancelled(start)) => {
                result.cancelled.push((*part, start));
                if let Some(index) = master {
                    result.rows[index].skipped.push(start);
                }
            }
            Err(error) => result.skipped.push(format!("{}: {error}", title(event))),
        }
    }
    for (row, part) in result.rows.iter().zip(&result.parts) {
        let attached = attached(&file.components[*part]);
        if !attached.is_empty() {
            result.attached.insert(row.id, attached);
        }
    }
    Ok(result)
}

/// What the event in a file is called.
pub fn name_in(text: &str) -> Option<String> {
    let file = ICalendar::parse(text).ok()?;
    file.components.iter().find(|part| part.component_type == ICalendarComponentType::VEvent)?.uid().map(Into::into)
}

/// Not in the standard, but everybody writes it, and RFC 7986 made it one.
fn name(file: &ICalendar) -> Option<String> {
    let calendar = file.components.iter().find(|part| part.component_type == ICalendarComponentType::VCalendar)?;
    let names = [ICalendarProperty::Name, ICalendarProperty::Other("X-WR-CALNAME".into())];
    names.iter().map(|name| text_of(calendar, name)).find(|name| !name.is_empty())
}

fn title(event: &ICalendarComponent) -> String {
    text_of(event, &ICalendarProperty::Summary)
}

fn text_of(event: &ICalendarComponent, name: &ICalendarProperty) -> String {
    let value = event.property(name).and_then(|entry| entry.values.first()).and_then(ICalendarValue::as_text);
    value.unwrap_or_default().trim().to_owned()
}

/// What an event has attached that a browser can open. Files within the file are left out, and so are those that a service
/// keeps for calendar programs (RFC 8607), because a browser is not signed in there.
fn attached(event: &ICalendarComponent) -> Vec<Attachable> {
    let web = event.properties(&ICalendarProperty::Attach).filter_map(|entry| {
        let address = match entry.values.first()? {
            ICalendarValue::Uri(Uri::Location(address)) | ICalendarValue::Text(address) => address,
            _ => return None,
        };
        let is_web = address
            .split_once("://")
            .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"));
        let is_open = is_web && entry.parameter(&ICalendarParameterName::ManagedId).is_none();
        let title = entry.parameter(&ICalendarParameterName::Filename).and_then(|name| name.as_text());
        is_open.then(|| Attachable::Web { address: address.clone(), title: title.unwrap_or_default().into() })
    });
    web.collect()
}

/// What the file calls its time zones, by the names everyone else uses. Outlook has names of its own.
fn zones(file: &ICalendar) -> HashMap<String, String> {
    let resolver = file.build_tz_resolver();
    let names = file.components.iter().flat_map(|part| &part.entries).filter_map(tzid);
    let known = names.filter_map(|name| {
        let zone = resolver.resolve(name)?.name()?.into_owned();
        time_zone(&zone).is_ok().then(|| (name.to_owned(), zone))
    });
    known.collect()
}

fn tzid(entry: &ICalendarEntry) -> Option<&str> {
    entry.parameter(&ICalendarParameterName::Tzid)?.as_text()
}

enum Exception {
    Changed(Box<Row>),
    /// It does not take place. The start is the one by the rule.
    Cancelled(DateTime),
}

struct Reader<'a> {
    file: &'a ICalendar,
    zones: HashMap<String, String>,
    home_zone: &'a str,
    calendar: Uuid,
    person: Uuid,
    repeat: Option<&'a Repeat>,
}

impl Reader<'_> {
    /// Usually one event. One with a list of extra dates becomes several, because a rule cannot say that.
    fn event(&self, event: &ICalendarComponent) -> Result<Vec<Row>> {
        let mut row = self.row(event)?;
        let rule = event.property(&ICalendarProperty::Rrule).and_then(|entry| match entry.values.first() {
            Some(ICalendarValue::RecurrenceRule(rule)) => Some(Repeat::Rule { rule: rule.to_string() }),
            _ => None,
        });
        // Whoever gave it a rule or took its dates away did not want ours any more.
        let ours =
            (rule.is_none() && event.has_property(&ICalendarProperty::Rdate)).then(|| self.ours(event)).flatten();
        let only_dates = rule.is_none() && ours.is_none();
        let repeat = rule.or(ours);
        if let Some(repeat) = &repeat {
            let (when, repeat) = tidy_rule(&row.when(), repeat, &time_zone(self.home_zone)?)?;
            row.set_when(when);
            row.repeat = Some(repeat);
            for entry in event.properties(&ICalendarProperty::Exdate) {
                let skipped: Vec<_> = self.stamps(entry).into_iter().map(|stamp| in_zone_of(&row, stamp)).collect();
                row.skipped.extend(skipped);
            }
        }
        let mut rows = vec![row];
        if only_dates {
            for entry in event.properties(&ICalendarProperty::Rdate) {
                for stamp in self.stamps(entry) {
                    let first = &rows[0];
                    let start = in_zone_of(first, stamp);
                    if rows.iter().any(|row| row.starts == start) {
                        continue;
                    }
                    let mut extra = Row { id: Uuid::now_v7(), repeat: None, skipped: vec![], ..first.clone() };
                    extra.ends = start.saturating_add(first.ends - first.starts);
                    extra.starts = start;
                    rows.push(extra);
                }
            }
        }
        Ok(rows)
    }

    fn ours(&self, event: &ICalendarComponent) -> Option<Repeat> {
        let written = event.property(&ICalendarProperty::Other(OUR_REPEAT.into()));
        let written = written.and_then(|entry| serde_json::from_str(entry.values.first()?.as_text()?).ok());
        written.or_else(|| self.repeat.filter(|repeat| matches!(repeat, Repeat::Days { .. })).cloned())
    }

    fn exception(&self, event: &ICalendarComponent, series: Option<&Row>) -> Result<Exception> {
        let mut row = self.row(event)?;
        let original = event.property(&ICalendarProperty::RecurrenceId).and_then(|entry| self.stamps(entry).pop());
        // Without the event it belongs to, it is still something that happens.
        if let (Some(series), Some(original)) = (series, original) {
            let original = in_zone_of(series, original);
            if row.status == EventStatus::Cancelled {
                return Ok(Exception::Cancelled(original));
            }
            (row.series_id, row.original) = (Some(series.id), Some(original));
        }
        Ok(Exception::Changed(Box::new(row)))
    }

    fn row(&self, event: &ICalendarComponent) -> Result<Row> {
        let status = match event.status() {
            Some(ICalendarStatus::Tentative) => EventStatus::Tentative,
            Some(ICalendarStatus::Cancelled) => EventStatus::Cancelled,
            _ => EventStatus::Confirmed,
        };
        let when = self.when(event)?;
        hub_dates::check_when(&when)?;
        let details = EventDetails {
            calendar: self.calendar,
            title: title(event).chars().take(500).collect(),
            when,
            repeat: None,
            location: text_of(event, &ICalendarProperty::Location),
            notes: text_of(event, &ICalendarProperty::Description),
            color: None,
            icon: None,
            busy: event.transparency() != Some(&ICalendarTransparency::Transparent),
            status,
            reminders: self.reminders(event),
            people: vec![],
            guests: None,
            meeting: None,
        };
        let mut row = Row::new(details, Some(self.person));
        row.uid = event.uid().map(Into::into);
        Ok(row)
    }

    fn when(&self, event: &ICalendarComponent) -> Result<When> {
        let stamp = |name| event.property(name).and_then(|entry| self.stamps(entry).into_iter().next());
        let start = stamp(&ICalendarProperty::Dtstart);
        let start = start.ok_or_else(|| CalendarError::Invalid("it has no start".into()))?;
        let length = event.property(&ICalendarProperty::Duration).and_then(|entry| match entry.values.first() {
            Some(ICalendarValue::Duration(length)) => Some(length.as_seconds()),
            _ => None,
        });
        let end = stamp(&ICalendarProperty::Dtend).or_else(|| {
            let at = start.at.checked_add(length?.seconds()).ok()?;
            Some(Stamp { at, zone: start.zone.clone() })
        });
        Ok(match (start.zone, end) {
            (None, end) => {
                let first = start.at.date();
                // Files name the day after the last one.
                let last = end.map_or(first, |end| end.at.date().saturating_sub(1.day()));
                When::Days { first, last: last.max(first) }
            }
            (Some(zone), end) => {
                let end = end.unwrap_or(Stamp { at: start.at, zone: None });
                let end_time_zone = end.zone.filter(|end| *end != zone);
                When::Times { start: start.at, end: end.at, time_zone: zone, end_time_zone }
            }
        })
    }

    fn stamps(&self, entry: &ICalendarEntry) -> Vec<Stamp> {
        let zone = tzid(entry).and_then(|name| self.zones.get(name)).map_or(self.home_zone, String::as_str);
        let values = entry.values.iter().filter_map(ICalendarValue::as_partial_date_time);
        values.filter_map(|value| self.stamp(value, zone)).collect()
    }

    fn stamp(&self, value: &PartialDateTime, zone: &str) -> Option<Stamp> {
        let day = Date::new(value.year?.try_into().ok()?, value.month? as i8, value.day? as i8).ok()?;
        let Some(hour) = value.hour else {
            return Some(Stamp { at: day.to_datetime(Time::midnight()), zone: None });
        };
        let second = value.second.unwrap_or(0).min(59);
        let time = Time::new(hour as i8, value.minute.unwrap_or(0) as i8, second as i8, 0).ok()?;
        let mut at = day.to_datetime(time);
        if value.tz_hour.is_some() {
            // In UTC, which is nobody's clock at home.
            at = time_zone(zone).ok()?.to_datetime(TimeZone::UTC.to_timestamp(at).ok()?);
        }
        Some(Stamp { at, zone: Some(zone.to_owned()) })
    }

    fn reminders(&self, event: &ICalendarComponent) -> Vec<i32> {
        let alarms = event.component_ids.iter().filter_map(|id| self.file.component_by_id(*id));
        let minutes = alarms.filter_map(|alarm| match alarm.property(&ICalendarProperty::Trigger)?.values.first()? {
            ICalendarValue::Duration(before) => i32::try_from(-before.as_seconds() / 60).ok(),
            _ => None,
        });
        let mut minutes: Vec<i32> = minutes.take(20).collect();
        minutes.sort_unstable();
        minutes.dedup();
        minutes
    }
}

/// The same moment on the clocks of an event.
fn in_zone_of(row: &Row, stamp: Stamp) -> DateTime {
    match (&row.time_zone, &stamp.zone) {
        (None, _) => stamp.at.date().to_datetime(Time::midnight()),
        (Some(ours), Some(theirs)) if ours != theirs => {
            let moment = time_zone(theirs).ok().and_then(|zone| zone.to_timestamp(stamp.at).ok());
            moment.and_then(|moment| Some(time_zone(ours).ok()?.to_datetime(moment))).unwrap_or(stamp.at)
        }
        _ => stamp.at,
    }
}

/// `rows` may come from several calendars. Without a `name` it is a file for one event.
pub fn write(name: &str, rows: &[Row], viewer: &TimeZone) -> Result<String> {
    let mut file = build(name, rows, viewer)?;
    // Some programs do not know time zones by their names.
    file.add_missing_timezones();
    Ok(file.to_string())
}

/// Has one event for each row, in the same order.
fn build(name: &str, rows: &[Row], viewer: &TimeZone) -> Result<ICalendar> {
    let mut root = ICalendarComponent::new(ICalendarComponentType::VCalendar);
    let text = |value: &str| ICalendarValue::Text(value.into());
    root.add_property(ICalendarProperty::Version, text("2.0"));
    root.add_property(ICalendarProperty::Prodid, text("-//Private Home Hub//EN"));
    if !name.is_empty() {
        root.add_property(ICalendarProperty::Other("X-WR-CALNAME".into()), text(name));
    }

    let names: HashMap<Uuid, String> = rows.iter().map(|row| (row.id, uid(row))).collect();
    let mut parts = vec![root];
    for row in rows {
        let mut event = ICalendarComponent::new(ICalendarComponentType::VEvent);
        let name = row.series_id.and_then(|series| names.get(&series)).cloned().unwrap_or_else(|| uid(row));
        event.add_uid(&name);
        event.entries.push(utc(ICalendarProperty::Dtstamp, row.updated_at));
        let zone = row.time_zone.as_deref();
        event.entries.push(stamps(ICalendarProperty::Dtstart, &[row.starts], zone));
        let end = if zone.is_some() { row.ends } else { row.ends.saturating_add(1.day()) };
        event.entries.push(stamps(ICalendarProperty::Dtend, &[end], row.end_time_zone.as_deref().or(zone)));
        if let (Some(original), Some(_)) = (row.original, row.series_id) {
            event.entries.push(stamps(ICalendarProperty::RecurrenceId, &[original], zone));
        }
        event.add_property(ICalendarProperty::Summary, text(&row.title));
        for (name, value) in
            [(ICalendarProperty::Location, &row.location), (ICalendarProperty::Description, &row.notes)]
        {
            if !value.is_empty() {
                event.add_property(name, text(value));
            }
        }
        let status = match row.status {
            EventStatus::Confirmed => ICalendarStatus::Confirmed,
            EventStatus::Tentative => ICalendarStatus::Tentative,
            EventStatus::Cancelled => ICalendarStatus::Cancelled,
        };
        event.add_property(ICalendarProperty::Status, ICalendarValue::Status(status));
        if !row.busy {
            let free = ICalendarValue::Transparency(ICalendarTransparency::Transparent);
            event.add_property(ICalendarProperty::Transp, free);
        }
        write_repeat(&mut event, row, viewer)?;

        let alarms = row.reminders.iter().enumerate().map(|(index, minutes)| {
            let mut alarm = ICalendarComponent::new(ICalendarComponentType::VAlarm);
            alarm.add_property(ICalendarProperty::Action, text("DISPLAY"));
            alarm.add_property(ICalendarProperty::Description, text(&row.title));
            let before = calcard::icalendar::ICalendarDuration::from_seconds(-i64::from(*minutes) * 60);
            alarm.add_property(ICalendarProperty::Trigger, ICalendarValue::Duration(before));
            (parts.len() as u32 + 1 + index as u32, alarm)
        });
        let alarms: Vec<_> = alarms.collect();
        event.component_ids = alarms.iter().map(|(id, _)| *id).collect();
        let id = parts.len() as u32;
        parts[0].component_ids.push(id);
        parts.push(event);
        parts.extend(alarms.into_iter().map(|(_, alarm)| alarm));
    }
    Ok(ICalendar { components: parts })
}

fn write_repeat(event: &mut ICalendarComponent, row: &Row, viewer: &TimeZone) -> Result<()> {
    let zone = row.time_zone.as_deref();
    match &row.repeat {
        None => return Ok(()),
        Some(Repeat::Rule { rule }) => {
            event.entries.push(rule_entry(&hub_dates::rule_for_files(rule, &row.when())?)?);
        }
        Some(repeat @ Repeat::Days { days, until }) => {
            let ours = serde_json::to_string(repeat).map_err(|error| CalendarError::Invalid(error.to_string()))?;
            event.add_property(ICalendarProperty::Other(OUR_REPEAT.into()), ICalendarValue::Text(ours));
            let zone = zone.map(time_zone).transpose()?.unwrap_or(viewer.clone());
            let first = row.starts.date();
            let to = first.saturating_add(YEARS_OF_DATES.years());
            let to = until.map_or(to, |until| to.min(until.saturating_add(1.day())));
            let found = rule_days(days, first, to, &zone).into_iter();
            let starts: Vec<_> = found.map(|found| found.day.to_datetime(row.starts.time())).collect();
            event.entries.push(stamps(ICalendarProperty::Rdate, &starts, row.time_zone.as_deref()));
        }
    }
    if !row.skipped.is_empty() {
        event.entries.push(stamps(ICalendarProperty::Exdate, &row.skipped, zone));
    }
    Ok(())
}

/// The library only reads rules as part of a file, so this reads a very small one.
fn rule_entry(rule: &str) -> Result<ICalendarEntry> {
    let file = format!("BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nRRULE:{rule}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n");
    let entries = ICalendar::parse(file).ok().into_iter().flat_map(|file| file.components).flat_map(|c| c.entries);
    let mut rules = entries.filter(|entry| entry.name == ICalendarProperty::Rrule);
    rules.next().ok_or_else(|| CalendarError::Invalid("a repeat cannot be written".into()))
}

pub fn uid(row: &Row) -> String {
    row.uid.clone().unwrap_or_else(|| row.id.to_string())
}

fn stamps(name: ICalendarProperty, at: &[DateTime], zone: Option<&str>) -> ICalendarEntry {
    let values = at.iter().map(|at| ICalendarValue::PartialDateTime(Box::new(partial(*at, zone.is_some())))).collect();
    let param = match zone {
        Some(zone) => ICalendarParameter::tzid(zone.to_owned()),
        None => ICalendarParameter::value(ICalendarValueType::Date),
    };
    ICalendarEntry::new(name).with_param(param).with_values(values)
}

fn utc(name: ICalendarProperty, at: Timestamp) -> ICalendarEntry {
    let mut value = partial(TimeZone::UTC.to_datetime(at), true);
    (value.tz_hour, value.tz_minute) = (Some(0), Some(0));
    ICalendarEntry::new(name).with_value(ICalendarValue::PartialDateTime(Box::new(value)))
}

fn partial(at: DateTime, with_time: bool) -> PartialDateTime {
    let time = |part: i8| with_time.then_some(part as u8);
    PartialDateTime {
        year: Some(at.year() as u16),
        month: Some(at.month() as u8),
        day: Some(at.day() as u8),
        hour: time(at.hour()),
        minute: time(at.minute()),
        second: time(at.second()),
        ..PartialDateTime::default()
    }
}
