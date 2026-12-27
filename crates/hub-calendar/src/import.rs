//! Calendar files that people bring here, once or again and again.
//!
//! A newer version of a file updates what it brought before. But whatever somebody changed, moved or deleted here since
//! then stays that way, because this is where the calendar lives now.

use std::collections::{HashMap, HashSet};

use hub_protocol::{
    Audience,
    calendar::{CalendarContent, CalendarDetails, CalendarFile, Imported},
    colors,
};
use uuid::Uuid;

use crate::{
    Calendars, Result, Viewer, check_calendar,
    follow::{by_name, changes},
    ics,
    items::checked,
    linked::{Linked, with_new},
    store::{Change, Row, Store},
};

/// This many events of a file are shown before somebody imports it.
const SHOWN: usize = 100;

/// Says what is in a file, and changes nothing.
pub fn look_into(viewer: Viewer, file: &str, zone: &str) -> Result<CalendarFile> {
    let file = ics::read(file, Uuid::nil(), viewer.person, zone)?;
    // An occurrence that is different belongs to its event.
    let events = file.rows.iter().filter(|row| row.series_id.is_none());
    let mut events: Vec<_> = events.map(Row::details).collect();
    events.sort_by_key(|event| event.when.start());
    let count = events.len();
    events.truncate(SHOWN);
    Ok(CalendarFile { name: file.name, count, events, skipped: file.skipped.len() })
}

impl Calendars {
    /// Adds the events of a file to a calendar.
    pub async fn import(&self, viewer: Viewer, calendar: Uuid, file: &str, zone: &str) -> Result<Imported> {
        let stores = self.stores(viewer).await?;
        let calendar = stores.writable(calendar).await?;
        let file = ics::read(file, calendar.id, viewer.person, zone)?;
        let elsewhere = stores.names_from_elsewhere().await?;
        take_in(stores.of(calendar.audience)?, &self.linked, calendar.id, file, &elsewhere).await
    }

    /// Takes out what somebody imported before they connected the calendar it is in, so that it is not there twice.
    /// Only where everybody who sees the copy sees the calendar too, and not if somebody changed the copy.
    pub(crate) async fn drop_copies(&self, viewer: Uuid, connected: &Store, calendar: Uuid) -> Result<()> {
        let rows = connected.events_of(calendar).await?;
        let names: HashSet<String> = rows.iter().filter(|row| row.series_id.is_none()).map(ics::uid).collect();
        let mut stores = vec![Store::open(self.private.open(viewer).await?.home, Audience::Private).await?];
        if connected.audience != Audience::Private {
            stores.push(connected.clone());
        }
        for store in stores {
            for calendar in store.with_imports().await? {
                let marks = store.marks(calendar).await?;
                let copies = grouped(store.events_of(calendar).await?).into_iter().filter(|(name, rows)| {
                    names.contains(name) && marks.get(name).is_some_and(|said| *said == mark(rows))
                });
                let alone = copies.flat_map(|(_, rows)| rows).filter(|row| row.series_id.is_none());
                let changes: Vec<Change> = alone.map(|row| Change::Delete(row.id)).collect();
                if !changes.is_empty() {
                    store.apply(changes).await?;
                }
            }
        }
        Ok(())
    }

    /// Gives a file a calendar of its own that only this person can see, or finds the one it got before.
    pub async fn bring(&self, viewer: Viewer, name: &str, file: &str, zone: &str) -> Result<Imported> {
        let mut file = ics::read(file, Uuid::nil(), viewer.person, zone)?;
        let stores = self.stores(viewer).await?;
        let elsewhere = stores.names_from_elsewhere().await?;
        let store = stores.private()?;
        if file.rows.is_empty() {
            return Ok(Imported { calendar: None, events: 0, new: 0, skipped: file.skipped });
        }
        let mut names: Vec<String> = grouped(file.rows.clone()).into_keys().collect();
        names.sort_unstable();
        let calendar = match store.imported_into(&names).await? {
            Some(calendar) => calendar,
            None => {
                let there = store.calendars().await?;
                let details = CalendarDetails {
                    name: name.trim().chars().take(60).collect(),
                    description: String::new(),
                    color: colors::free(there.iter().map(|calendar| calendar.details.color.as_str())).into(),
                    icon: None,
                    people: vec![],
                    content: CalendarContent::Events,
                };
                store.add_calendar(check_calendar(details)?).await?.id
            }
        };
        debug_assert_eq!(store.audience, Audience::Private);
        for row in &mut file.rows {
            row.calendar_id = calendar;
        }
        take_in(&store, &self.linked, calendar, file, &elsewhere).await
    }
}

/// An event with all its changed occurrences, by its name in the file.
fn grouped(rows: Vec<Row>) -> HashMap<String, Vec<Row>> {
    let mut groups: HashMap<String, Vec<Row>> = HashMap::new();
    for ((name, ..), row) in by_name(rows) {
        groups.entry(name).or_default().push(row);
    }
    groups
}

/// A fingerprint of everything a file can say about an event. It is the same for the rows that were read and for those
/// that were stored, as long as nobody changes them.
fn mark(rows: &[Row]) -> String {
    let mut said: Vec<_> = rows
        .iter()
        .map(|row| {
            let what = (&row.title, &row.location, &row.notes, row.busy, row.status, &row.reminders);
            let when = (row.starts, row.ends, &row.time_zone, &row.end_time_zone, row.original);
            serde_json::to_string(&(when, &row.repeat, &row.skipped, what)).expect("plain data")
        })
        .collect();
    said.sort_unstable();
    blake3::hash(said.join("\n").as_bytes()).to_hex().to_string()
}

struct Plan {
    changes: Vec<Change>,
    marks: Vec<(String, String)>,
    new: usize,
}

/// Decides what a file changes. `marks` is what the files before it said.
fn plan(calendar: Uuid, stored: Vec<Row>, read: Vec<Row>, marks: &HashMap<String, String>) -> Plan {
    let mut stored = grouped(stored);
    let (mut before, mut after) = (vec![], vec![]);
    let mut plan = Plan { changes: vec![], marks: vec![], new: 0 };
    for (name, rows) in grouped(read) {
        let says = mark(&rows);
        let here = stored.remove(&name).unwrap_or_default();
        match marks.get(&name) {
            Some(said) if *said == says => continue,
            // Changed here or gone from here.
            Some(said) if here.is_empty() || mark(&here) != *said => {}
            Some(_) => {
                before.extend(here);
                after.extend(rows);
            }
            // It came here in another way, such as from a calendar program.
            None if !here.is_empty() => {}
            None => {
                plan.new += 1;
                after.extend(rows);
            }
        }
        plan.marks.push((name, says));
    }
    plan.changes = changes(calendar, before, after);
    plan
}

/// `elsewhere` are events that get here on their own already, so that a copy would show them twice.
async fn take_in(
    store: &Store,
    linked: &Linked,
    calendar: Uuid,
    file: ics::File,
    elsewhere: &HashSet<String>,
) -> Result<Imported> {
    let ics::File { rows, attached, mut skipped, .. } = file;
    let mut read = vec![];
    for row in rows {
        let title = row.title.clone();
        match checked(row) {
            Ok(row) => read.push(row),
            Err(error) => skipped.push(format!("{title}: {error}")),
        }
    }
    let events = read.len();
    let read =
        grouped(read).into_iter().filter(|(name, _)| !elsewhere.contains(name)).flat_map(|(_, rows)| rows).collect();
    let plan = plan(calendar, store.events_of(calendar).await?, read, &store.marks(calendar).await?);
    linked.follow(&with_new(&plan.changes, &attached)).await?;
    store.take_in(calendar, plan.changes, &plan.marks).await?;
    Ok(Imported { calendar: Some(calendar), events, new: plan.new, skipped })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRAINING: &str =
        "UID:a\r\nSUMMARY:Training\r\nDTSTART:20270504T160000Z\r\nDTEND:20270504T170000Z\r\nRRULE:FREQ=WEEKLY";
    const MOVED: &str = "UID:a\r\nRECURRENCE-ID:20270511T160000Z\r\nSUMMARY:Training\r\nDTSTART:20270511T180000Z\r\nDTEND:20270511T190000Z";
    const GAME: &str = "UID:b\r\nSUMMARY:Game\r\nDTSTART;VALUE=DATE:20270508";
    const FINAL: &str = "UID:b\r\nSUMMARY:Final\r\nDTSTART;VALUE=DATE:20270509";

    fn file(events: &[&str]) -> Vec<Row> {
        let events: String = events.iter().map(|event| format!("BEGIN:VEVENT\r\n{event}\r\nEND:VEVENT\r\n")).collect();
        let text = format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{events}END:VCALENDAR\r\n");
        ics::read(&text, Uuid::nil(), Uuid::nil(), "Europe/Copenhagen").unwrap().rows
    }

    /// What is stored and remembered after a first import.
    fn first(events: &[&str]) -> (Vec<Row>, HashMap<String, String>) {
        let plan = plan(Uuid::nil(), vec![], file(events), &HashMap::new());
        let rows = plan.changes.into_iter().map(|change| match change {
            Change::Add(row) => row,
            other => panic!("nothing was there: {other:?}"),
        });
        (rows.collect(), plan.marks.into_iter().collect())
    }

    #[test]
    fn the_same_file_changes_nothing() {
        let (stored, marks) = first(&[TRAINING, MOVED, GAME]);
        assert_eq!((stored.len(), marks.len()), (3, 2));
        let again = plan(Uuid::nil(), stored, file(&[GAME, MOVED, TRAINING]), &marks);
        assert!(again.changes.is_empty() && again.marks.is_empty() && again.new == 0);
        // Not even if everything was deleted here.
        assert!(plan(Uuid::nil(), vec![], file(&[TRAINING, GAME]), &marks).changes.is_empty());
    }

    #[test]
    fn a_newer_file_updates_what_nobody_touched() {
        let (mut stored, marks) = first(&[TRAINING, GAME]);
        let game = stored.iter_mut().find(|row| row.title == "Game").unwrap();
        // Files know nothing of this, so it is no reason to leave the event alone, and it stays.
        game.icon = Some("⚽".into());
        let id = game.id;
        let newer = plan(Uuid::nil(), stored.clone(), file(&[TRAINING, FINAL]), &marks);
        let [Change::Update(row)] = &newer.changes[..] else { panic!("{:?}", newer.changes) };
        assert_eq!((row.id, row.title.as_str(), row.icon.as_deref()), (id, "Final", Some("⚽")));

        // Somebody corrected it here.
        stored.iter_mut().find(|row| row.id == id).unwrap().location = "At the new field".into();
        assert!(plan(Uuid::nil(), stored, file(&[TRAINING, FINAL]), &marks).changes.is_empty());
    }

    #[test]
    fn what_a_file_leaves_out_stays() {
        let (stored, marks) = first(&[TRAINING, GAME]);
        assert!(plan(Uuid::nil(), stored, file(&[GAME]), &marks).changes.is_empty());
    }
}
