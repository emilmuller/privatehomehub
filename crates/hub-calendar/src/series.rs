//! What a change to a repeating event means for the event itself, its changed occurrences and its deleted ones.
//!
//! Nothing here touches the database: it turns what is there and what somebody wants into a list of changes.

use hub_dates::{happens_at, move_rule, stop_before, tidy_rule};
use hub_protocol::calendar::{EventDetails, Repeat, Scope, When};
use jiff::{ToSpan, civil::DateTime, tz::TimeZone};
use uuid::Uuid;

use crate::{
    CalendarError, Result,
    store::{Change, Row},
};

/// A repeating event with all its changed occurrences.
pub struct Series {
    pub event: Row,
    pub exceptions: Vec<Row>,
}

/// Where somebody was when they made a change.
pub struct Edit {
    pub scope: Scope,
    /// The occurrence they had open. None if it was the event itself.
    pub original: Option<DateTime>,
    pub details: EventDetails,
}

impl Series {
    /// Returns the event to show afterwards, and what to change.
    pub fn edit(self, edit: Edit, zone: &TimeZone) -> Result<(Uuid, Vec<Change>)> {
        let Edit { scope, original, details } = edit;
        let (Some(original), true) = (original, self.event.repeat.is_some()) else {
            let base = self.event.when();
            return self.edit_all(&base, details, zone);
        };
        let open = self.exceptions.iter().find(|row| row.original == Some(original)).cloned();
        // What they saw before they changed it, to find out how far they moved it.
        let base = open.as_ref().map_or_else(|| at(&self.event.when(), original), Row::when);
        match scope {
            Scope::This => match open {
                Some(mut row) => {
                    row.set(EventDetails { repeat: None, ..details });
                    Ok((row.id, vec![Change::Update(row)]))
                }
                None => {
                    self.check(original, zone)?;
                    let mut row = Row::new(EventDetails { repeat: None, ..details }, self.event.created_by);
                    (row.series_id, row.original) = (Some(self.event.id), Some(original));
                    Ok((row.id, vec![Change::Add(row)]))
                }
            },
            Scope::All => self.edit_all(&base, details, zone),
            Scope::ThisAndLater if original <= self.event.starts => self.edit_all(&base, details, zone),
            Scope::ThisAndLater => self.split(original, &base, details, zone),
        }
    }

    /// One occurrence as people see it, or the event itself.
    pub fn shown(&self, original: Option<DateTime>, zone: &TimeZone) -> Result<EventDetails> {
        let (Some(original), true) = (original, self.event.repeat.is_some()) else { return Ok(self.event.details()) };
        if let Some(changed) = self.exceptions.iter().find(|row| row.original == Some(original)) {
            return Ok(EventDetails { repeat: self.event.repeat.clone(), ..changed.details() });
        }
        self.check(original, zone)?;
        let details = self.event.details();
        Ok(EventDetails { when: at(&details.when, original), ..details })
    }

    pub fn delete(mut self, scope: Scope, original: Option<DateTime>, zone: &TimeZone) -> Result<Vec<Change>> {
        let (Some(original), Some(repeat)) = (original, &self.event.repeat) else {
            return Ok(vec![Change::Delete(self.event.id)]);
        };
        match scope {
            Scope::All => Ok(vec![Change::Delete(self.event.id)]),
            Scope::ThisAndLater if original <= self.event.starts => Ok(vec![Change::Delete(self.event.id)]),
            Scope::ThisAndLater => {
                let (before, _) = stop_before(&self.event.when(), repeat, original, zone)?;
                self.event.repeat = Some(before);
                self.event.skipped.retain(|start| *start < original);
                let gone = self.exceptions.iter().filter(|row| row.original >= Some(original));
                let mut changes: Vec<_> = gone.map(|row| Change::Delete(row.id)).collect();
                changes.push(Change::Update(self.event));
                Ok(changes)
            }
            Scope::This => {
                let exception = self.exceptions.iter().find(|row| row.original == Some(original));
                let mut changes: Vec<_> = exception.map(|row| Change::Delete(row.id)).into_iter().collect();
                if changes.is_empty() {
                    self.check(original, zone)?;
                }
                self.event.skipped.push(original);
                changes.push(Change::Update(self.event));
                Ok(changes)
            }
        }
    }

    fn check(&self, original: DateTime, zone: &TimeZone) -> Result<()> {
        let repeat = self.event.repeat.as_ref();
        let exists = repeat.map(|repeat| happens_at(&self.event.when(), repeat, original, zone)).transpose()?;
        if exists == Some(true) && !self.event.skipped.contains(&original) {
            Ok(())
        } else {
            Err(CalendarError::NotFound)
        }
    }

    fn edit_all(self, base: &When, details: EventDetails, zone: &TimeZone) -> Result<(Uuid, Vec<Change>)> {
        let Self { event, exceptions } = self;
        let (id, first) = (event.id, event.when());
        let mut changed = event.clone();
        changed.set(details);
        let kept = Kept { skipped: event.skipped, exceptions };
        let changes = settle(changed, &first, event.repeat.as_ref(), base, kept, zone, Change::Update)?;
        Ok((id, changes))
    }

    /// Ends the event before an occurrence and starts a new one from there.
    fn split(
        mut self,
        original: DateTime,
        base: &When,
        details: EventDetails,
        zone: &TimeZone,
    ) -> Result<(Uuid, Vec<Change>)> {
        let whole = self.event.repeat.clone().unwrap_or(Repeat::Rule { rule: String::new() });
        let (before, after) = stop_before(&self.event.when(), &whole, original, zone)?;
        let same_repeat = details.repeat.as_ref() == Some(&whole);
        let mut later = Row::new(details, self.event.created_by);
        if same_repeat {
            later.repeat = Some(after.clone());
        }
        let moved = self.exceptions.into_iter().filter(|row| row.original >= Some(original)).collect();
        let (skipped, earlier) = self.event.skipped.iter().partition(|start| **start >= original);
        let first = at(&self.event.when(), original);
        self.event.repeat = Some(before);
        self.event.skipped = earlier;

        let id = later.id;
        let kept = Kept { skipped, exceptions: moved };
        // The new event has to exist before occurrences can move over to it.
        let mut changes = settle(later, &first, Some(&after), base, kept, zone, Change::Add)?;
        changes.push(Change::Update(self.event));
        Ok((id, changes))
    }
}

/// What people did to single occurrences.
struct Kept {
    skipped: Vec<DateTime>,
    exceptions: Vec<Row>,
}

/// Works out when a changed event starts, and lets everything that belongs to it follow.
///
/// `row` holds what somebody entered, whose time is about the occurrence they had open (`base`). `first` and
/// `before` are the start and the repeat until now.
fn settle(
    mut row: Row,
    first: &When,
    before: Option<&Repeat>,
    base: &When,
    kept: Kept,
    zone: &TimeZone,
    save: fn(Row) -> Change,
) -> Result<Vec<Change>> {
    let wanted = row.when();
    let moved_by = wanted.start() - base.start();
    let when = if wanted == *base { first.clone() } else { at(&wanted, first.start().saturating_add(moved_by)) };
    hub_dates::check_when(&when)?;

    let Some(repeat) = &row.repeat else {
        // It happens only once from now on. Changed occurrences of something that does not repeat make no sense.
        row.set_when(if before.is_some() { wanted } else { when });
        row.skipped = vec![];
        let mut changes = vec![save(row)];
        changes.extend(kept.exceptions.into_iter().map(|row| Change::Delete(row.id)));
        return Ok(changes);
    };

    let same = Some(repeat) == before;
    let repeat = if same { move_rule(repeat, base.start().date(), wanted.start().date()) } else { repeat.clone() };
    let untouched = same && when == *first;
    let (when, repeat) = if untouched { (when, repeat) } else { tidy_rule(&when, &repeat, zone)? };
    row.set_when(when.clone());
    row.repeat = Some(repeat.clone());

    let follow = |start: DateTime| if same { start.saturating_add(moved_by) } else { start };
    let exists = |start: DateTime| untouched || happens_at(&when, &repeat, start, zone).unwrap_or(false);
    row.skipped = kept.skipped.into_iter().map(follow).filter(|start| exists(*start)).collect();
    let (series, calendar) = (row.id, row.calendar_id);
    let mut changes = vec![save(row)];
    for mut exception in kept.exceptions {
        let old = exception.clone();
        let original = exception.original.map(follow).filter(|start| exists(*start));
        // One that has no place in the new pattern stays on the calendar as an event of its own.
        (exception.series_id, exception.original) = (original.map(|_| series), original);
        exception.calendar_id = calendar;
        if exception != old {
            changes.push(Change::Update(exception));
        }
    }
    Ok(changes)
}

/// The same length of time from another start on.
fn at(when: &When, start: DateTime) -> When {
    match when {
        When::Days { first, last } => {
            let first_day = start.date();
            When::Days { first: first_day, last: first_day.saturating_add((*last - *first).get_days().days()) }
        }
        When::Times { start: from, end, time_zone, end_time_zone } => When::Times {
            start,
            end: start.saturating_add(*end - *from),
            time_zone: time_zone.clone(),
            end_time_zone: end_time_zone.clone(),
        },
    }
}
