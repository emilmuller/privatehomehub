//! Brings together what two sides did to the same event since they were last in line.

use std::collections::{HashMap, hash_map::Entry};

use hub_protocol::attachments::{Attachable, ChangeAttachments};
use jiff::civil::DateTime;
use uuid::Uuid;

use super::book::{Known, mark_of};
use crate::{
    Result,
    ics::{self, Aspect, differences},
    items::checked,
    linked::Attached,
    store::{Change, Row},
};

/// What stays the same about an event in every version of its file: which one it is among those that stand alone, or
/// the occurrence it replaces of one of them.
type Place = (usize, Option<DateTime>);

/// The events of a file by their places.
#[derive(Default)]
struct Events {
    places: HashMap<Place, Row>,
    /// The ids of the ones that stand alone.
    alone: Vec<Uuid>,
    attached: HashMap<Place, Vec<Attachable>>,
}

impl Events {
    /// An occurrence that is like all others has what they have.
    fn attached_at(&self, place: &Place) -> &[Attachable] {
        let place = if self.places.contains_key(place) { *place } else { (place.0, None) };
        self.attached.get(&place).map(Vec::as_slice).unwrap_or_default()
    }
}

fn read(text: &str, home_zone: &str) -> Result<Events> {
    let Events { mut places, mut alone, mut attached } = Events::default();
    let mut file = ics::read(text, Uuid::nil(), Uuid::nil(), home_zone)?;
    for row in file.rows {
        // What the hub would not take from a person, it does not take from a service either.
        let Ok(row) = checked(Row { created_by: None, ..row }) else { continue };
        let place = match row.series_id {
            None => {
                alone.push(row.id);
                (alone.len() - 1, None)
            }
            Some(series) => {
                let Some(series) = alone.iter().position(|id| *id == series) else { continue };
                (series, row.original)
            }
        };
        if let Entry::Vacant(free) = places.entry(place) {
            attached.extend(file.attached.remove(&row.id).map(|attached| (place, attached)));
            free.insert(row);
        }
    }
    Ok(Events { places, alone, attached })
}

/// What both sides can do with a calendar.
#[derive(Debug, Clone, Copy)]
pub struct Ways {
    /// Whether changes from here go there.
    pub can_write: bool,
    /// Whether each side has reminders of its own, and never says a word about them.
    pub keeps_reminders: bool,
}

#[derive(Clone)]
pub struct Merged {
    pub changes: Vec<Change>,
    /// What the service attached and removed. It hears nothing of what people attach here, which can be private.
    pub attached: Attached,
    /// What to remember. Without a mark, there is something the service has to hear.
    pub known: Known,
}

/// `known` is what both sides had, `ours` are the rows it became as they are now, and `text` is what the service has
/// now. Whatever only one side changed is as that side wants it. If both changed the same, people here win.
pub fn merge(
    calendar: Uuid,
    known: Option<&Known>,
    ours: &[Row],
    (address, tag, text): (&str, Option<&str>, &str),
    home_zone: &str,
    Ways { can_write, keeps_reminders }: Ways,
) -> Result<Merged> {
    let ids = known.map(|known| known.events.as_slice()).unwrap_or_default();
    let mut stored: HashMap<Place, &Row> = HashMap::new();
    for row in ours {
        if let Some(index) = ids.iter().position(|id| *id == row.series_id.unwrap_or(row.id)) {
            stored.insert((index, row.original.filter(|_| row.series_id.is_some())), row);
        }
    }
    let last = match known.filter(|known| !known.file.is_empty()) {
        // What nobody could read says nothing about what was there.
        Some(known) => read(&known.file, home_zone).unwrap_or_default(),
        None => Events::default(),
    };
    let none = HashMap::new();
    let before = if can_write { &last.places } else { &none };
    let there = read(text, home_zone)?;
    let theirs = &there.places;

    let mut changes = vec![];
    let mut attached = vec![];
    let mut follow = |place: &Place, event: Uuid| {
        let was = if known.is_some_and(|known| known.attached) { last.attached_at(place) } else { &[] };
        let is = there.attached_at(place);
        let missing = |from: &[Attachable], all: &[Attachable]| -> Vec<Attachable> {
            all.iter().filter(|what| !from.contains(what)).cloned().collect()
        };
        let change = ChangeAttachments { add: missing(was, is), remove: missing(is, was) };
        if !change.is_empty() {
            attached.push((event, change));
        }
    };
    let mut versions = vec![];
    let mut is_same = true;
    let mut events: Vec<Uuid> = there.alone.clone();
    let mut places: Vec<&Place> = theirs.keys().collect();
    // First the events, then what replaces single occurrences of them.
    places.sort_unstable_by_key(|(index, original)| (original.is_some(), *index, *original));
    for place in places {
        let (mut new, mut was) = (theirs[place].clone(), before.get(place).cloned());
        if let Some(now) = stored.get(place).filter(|_| keeps_reminders) {
            new.reminders.clone_from(&now.reminders);
            was.iter_mut().for_each(|was| was.reminders.clone_from(&now.reminders));
        }
        let (new, was) = (&new, was.as_ref());
        let mut row = Row { calendar_id: calendar, ..new.clone() };
        if place.1.is_some() {
            row.series_id = Some(events[place.0]);
        }
        match (stored.get(place), was) {
            (Some(now), was) => {
                let mine = was.map(|was| differences(was, now)).unwrap_or_default();
                combine(&mut row, new, now, was, &mine);
                (row.id, row.version, row.created_by, row.updated_at) =
                    (now.id, now.version, now.created_by, now.updated_at);
                (row.file, row.color, row.icon) = (now.file.clone(), now.color.clone(), now.icon.clone());
                (row.people, row.meeting) = (now.people.clone(), now.meeting);
                is_same &= differences(&row, new).is_empty();
                if place.1.is_none() {
                    events[place.0] = row.id;
                }
                let is_new = row != **now;
                versions.push((row.id, row.version + i64::from(is_new)));
                follow(place, row.id);
                if is_new {
                    changes.push(Change::Update(row));
                }
            }
            // Somebody deleted it here, and nothing about it is new there.
            (None, Some(was)) if differences(was, new).is_empty() => {
                is_same = false;
                if place.1.is_none() {
                    // So that the next look at the rows sees that it is missing.
                    events[place.0] = ids.get(place.0).copied().unwrap_or(row.id);
                }
            }
            (None, _) => {
                let series_is_there = place.1.is_none()
                    || changes.iter().any(
                        |change| matches!(change, Change::Add(row) | Change::Update(row) if row.id == events[place.0]),
                    )
                    || stored.contains_key(&(place.0, None));
                if series_is_there {
                    versions.push((row.id, row.version));
                    follow(place, row.id);
                    changes.push(Change::Add(row));
                }
            }
        }
    }
    for (place, now) in &stored {
        if theirs.contains_key(place) {
            continue;
        }
        let is_untouched = before.get(place).is_some_and(|was| {
            let was =
                if keeps_reminders { Row { reminders: now.reminders.clone(), ..was.clone() } } else { was.clone() };
            differences(&was, now).is_empty()
        });
        if is_untouched || !can_write {
            // First, because a new event can have its place.
            changes.insert(0, Change::Delete(now.id));
        } else {
            is_same = false;
            versions.push((now.id, now.version));
        }
    }
    let mark = if is_same { mark_of(versions) } else { String::new() };
    let known = Known {
        address: address.into(),
        tag: tag.map(Into::into),
        file: text.into(),
        events,
        mark,
        problem: None,
        attached: true,
    };
    Ok(Merged { changes, attached, known })
}

/// Puts what people here changed on top of what the service has.
fn combine(row: &mut Row, theirs: &Row, now: &Row, was: Option<&Row>, mine: &[Aspect]) {
    for aspect in mine {
        match aspect {
            Aspect::Title => row.title.clone_from(&now.title),
            Aspect::Place => row.location.clone_from(&now.location),
            Aspect::Notes => row.notes.clone_from(&now.notes),
            Aspect::Status => row.status = now.status,
            Aspect::Busy => row.busy = now.busy,
            Aspect::Reminders => row.reminders.clone_from(&now.reminders),
            Aspect::Time => {
                (row.starts, row.ends) = (now.starts, now.ends);
                (row.time_zone, row.end_time_zone) = (now.time_zone.clone(), now.end_time_zone.clone());
                (row.repeat, row.skipped) = (now.repeat.clone(), now.skipped.clone());
                // Both took out single occurrences of the same series.
                let is_same_series = |other: &Row| {
                    (other.starts, &other.time_zone, &other.repeat) == (now.starts, &now.time_zone, &now.repeat)
                };
                if is_same_series(theirs) && was.is_some_and(is_same_series) {
                    row.skipped.extend(theirs.skipped.iter().filter(|day| !now.skipped.contains(day)));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ZONE: &str = "Europe/Copenhagen";
    const BOTH: Ways = Ways { can_write: true, keeps_reminders: false };

    fn file(lines: &str) -> String {
        format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:a\r\n{lines}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n")
    }

    /// What the database would have after some changes.
    fn after(mut rows: Vec<Row>, changes: Vec<Change>) -> Vec<Row> {
        for change in changes {
            match change {
                Change::Add(row) => rows.push(row),
                Change::Delete(id) => rows.retain(|row| row.id != id),
                Change::Update(new) => {
                    let row = rows.iter_mut().find(|row| row.id == new.id).unwrap();
                    *row = Row { version: new.version + 1, ..new };
                }
            }
        }
        rows
    }

    fn merged(known: Option<&Known>, ours: &[Row], text: &str) -> Merged {
        merge(Uuid::nil(), known, ours, ("https://a.example/a.ics", Some("\"1\""), text), ZONE, BOTH).unwrap()
    }

    #[test]
    fn both_sides_keep_what_they_changed() {
        let first = file("SUMMARY:Dinner\r\nLOCATION:Home\r\nDTSTART:20270504T160000Z\r\nDTEND:20270504T170000Z");
        let Merged { changes, known, .. } = merged(None, &[], &first);
        let mut rows = after(vec![], changes);
        assert_eq!(known.mark, super::super::book::mark(&rows));
        assert!(merged(Some(&known), &rows, &first).changes.is_empty());

        rows[0].title = "Dinner with Ida".into();
        rows[0].icon = Some("🍝".into());
        rows[0].version += 1;
        let second = first.replace("LOCATION:Home", "LOCATION:Harbour");
        let Merged { changes, known, .. } = merged(Some(&known), &rows, &second);
        let rows = after(rows, changes);
        let dinner = &rows[0];
        assert_eq!((dinner.title.as_str(), dinner.location.as_str()), ("Dinner with Ida", "Harbour"));
        assert_eq!(
            (dinner.icon.as_deref(), known.mark.as_str()),
            (Some("🍝"), ""),
            "the service has to hear of the title"
        );
        assert_eq!(known.events, [dinner.id]);
    }

    #[test]
    fn what_the_service_attaches_comes_along() {
        let web = |address: &str, title: &str| Attachable::Web { address: address.into(), title: title.into() };
        let ticket = web("https://drive.example/ticket", "Ticket.pdf");
        let map = web("https://maps.example/gate", "");
        let time = "SUMMARY:Swim\r\nDTSTART:20270504T160000Z\r\nRRULE:FREQ=WEEKLY";
        let first = file(&format!(
            "{time}\r\nATTACH;FILENAME=Ticket.pdf;FMTTYPE=application/pdf:https://drive.example/ticket\r\n\
             ATTACH;MANAGED-ID=7:https://calendar.example/only-for-programs\r\n\
             ATTACH;ENCODING=BASE64;VALUE=BINARY:SGVq"
        ));
        let new = merged(None, &[], &first);
        let mut rows = after(vec![], new.changes);
        let swim = rows[0].id;
        assert_eq!(new.attached, [(swim, ChangeAttachments::add([ticket.clone()]))]);
        // Nothing new there is nothing new here, also if somebody removed it here. What came before the hub read that is new.
        assert!(merged(Some(&new.known), &rows, &first).attached.is_empty());
        let old = Known { attached: false, ..new.known.clone() };
        assert_eq!(merged(Some(&old), &rows, &first).attached.len(), 1);

        // Another file takes its place, but not for one time that has the first one for itself.
        let one = "UID:a\r\nRECURRENCE-ID:20270511T160000Z\r\nSUMMARY:Swim\r\nDTSTART:20270511T170000Z\r\n\
                   ATTACH;FILENAME=Ticket.pdf:https://drive.example/ticket";
        let second =
            file(&format!("{time}\r\nATTACH:https://maps.example/gate\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\n{one}"));
        let next = merged(Some(&new.known), &rows, &second);
        assert_eq!(next.attached, [(swim, ChangeAttachments { add: vec![map], remove: vec![ticket] })]);
        rows = after(rows, next.changes);
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn whoever_only_deletes_an_occurrence_does_not_lose_another() {
        let first = file("SUMMARY:Swim\r\nDTSTART:20270504T160000Z\r\nRRULE:FREQ=WEEKLY\r\nEXDATE:20270511T160000Z");
        let Merged { changes, known, .. } = merged(None, &[], &first);
        let mut rows = after(vec![], changes);
        rows[0].skipped.push(jiff::civil::date(2027, 5, 18).at(18, 0, 0, 0));
        let second = first.replace("EXDATE:20270511T160000Z", "EXDATE:20270511T160000Z,20270525T160000Z");
        let rows = after(rows.clone(), merged(Some(&known), &rows, &second).changes);
        assert_eq!(rows[0].skipped.len(), 3);
    }

    #[test]
    fn a_calendar_to_look_at_says_what_the_service_says() {
        let first = file("SUMMARY:Shift\r\nDTSTART;VALUE=DATE:20270504");
        let Merged { changes, known, .. } = merged(None, &[], &first);
        let mut rows = after(vec![], changes);
        rows[0].title = "Free".into();
        let place = ("https://a.example/a.ics", None, first.as_str());
        let only_look = Ways { can_write: false, ..BOTH };
        let back = merge(Uuid::nil(), Some(&known), &rows, place, ZONE, only_look).unwrap();
        assert_eq!(after(rows, back.changes)[0].title, "Shift");
    }

    #[test]
    fn everybody_has_reminders_of_their_own_for_what_another_home_shares() {
        let first = file("SUMMARY:Shift\r\nDTSTART;VALUE=DATE:20270504");
        for can_write in [true, false] {
            let ways = Ways { can_write, keeps_reminders: true };
            fn place(text: &str) -> (&str, Option<&str>, &str) {
                ("home://a/a.ics", None, text)
            }
            let Merged { changes, known, .. } = merge(Uuid::nil(), None, &[], place(&first), ZONE, ways).unwrap();
            let mut rows = after(vec![], changes);
            rows[0].reminders = vec![30];
            let second = first.replace("Shift", "Late shift");
            let merged = merge(Uuid::nil(), Some(&known), &rows, place(&second), ZONE, ways).unwrap();
            let rows = after(rows, merged.changes);
            assert_eq!((rows[0].title.as_str(), &rows[0].reminders[..]), ("Late shift", &[30][..]));
            assert_eq!(merged.known.mark, super::super::book::mark(&rows), "there is nothing to tell them");
        }
    }
}
