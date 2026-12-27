//! Calendars that somebody else keeps on the internet, such as the ones of a school or a sports club.
//!
//! Their events are stored like all others, so that searching, reminders, the AI and other programs need to know nothing
//! about them. This part keeps them in line with the file at their address.

use std::{collections::HashMap, time::Duration};

use hub_home::Entry;
use hub_protocol::{
    Audience,
    calendar::{Calendar, CalendarContent},
};
use jiff::{civil::DateTime, tz::TimeZone};
use reqwest::{
    StatusCode,
    header::{ACCEPT, ETAG, HeaderMap, HeaderName, HeaderValue, IF_MODIFIED_SINCE, IF_NONE_MATCH, LAST_MODIFIED},
};
use uuid::Uuid;

use crate::{
    CalendarError, Calendars, Result, ics, invalid,
    items::{checked, like},
    linked::{Linked, with_new},
    outside::host_of,
    store::{Change, Row, Store},
};

/// How often the hub looks whether it is time to look at one of them.
const ROUND: Duration = Duration::from_secs(5 * 60);

const LARGEST: usize = 16 * 1024 * 1024;

/// What the hub knows about a calendar it follows.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    pub tag: Option<String>,
    pub modified: Option<String>,
}

pub struct Found {
    pub file: ics::File,
    seen: Seen,
}

impl Calendars {
    /// Keeps all followed calendars up to date, for as long as the hub runs.
    pub async fn keep_up(self) {
        loop {
            self.look_at_followed().await;
            tokio::time::sleep(ROUND).await;
        }
    }

    /// Brings the ones up to date that nobody looked at for a while.
    pub async fn look_at_followed(&self) {
        let mut homes = vec![(self.family.clone(), Audience::Home)];
        // Nobody has opened the others since the hub started.
        homes.extend(self.private.opened().into_iter().map(|private| (private.home, Audience::Private)));
        for (home, audience) in homes {
            if let Err(error) = self.look_around(home, audience).await {
                tracing::warn!("Followed calendars cannot be brought up to date: {error}");
            }
        }
    }

    async fn look_around(&self, home: hub_home::Home, audience: Audience) -> Result<()> {
        let store = Store::open(home, audience).await?;
        for (calendar, address, seen) in store.to_look_at().await? {
            let looked = self.look(&address, &seen).await;
            let problem = looked.as_ref().err().map(ToString::to_string);
            self.say_synced(&store, calendar, &address, problem, "The hub checks once an hour").await?;
            match looked {
                Ok(Some(found)) => {
                    if let Err(error) = take_over(&store, &self.linked, calendar, &address, found).await {
                        tracing::warn!("The followed calendar {calendar} cannot be saved: {error}");
                    }
                }
                Ok(None) => store.looked(calendar, &address, Ok(&seen)).await?,
                Err(error) => store.looked(calendar, &address, Err(&error.to_string())).await?,
            }
        }
        Ok(())
    }

    /// Writes down that the hub asked for a calendar somewhere else, for whoever can see the calendar.
    pub(crate) async fn say_synced(
        &self,
        store: &Store,
        calendar: Uuid,
        address: &str,
        problem: Option<String>,
        reason: &str,
    ) -> Result<()> {
        let Some(calendar) = store.calendar(calendar).await? else { return Ok(()) };
        let (key, name) = (format!("calendar:{}", calendar.id), &calendar.details.name);
        let said = match problem {
            None => Entry::hub(key, format!("Synced the calendar “{name}”")),
            Some(problem) => Entry::hub(key, format!("Couldn't sync the calendar “{name}”")).failed(problem),
        };
        let asked = match calendar.details.content.can_change() {
            true => "Changes made here, and a request for new events",
            false => "A request for new events",
        };
        self.journal.write_into(store.home(), said.routine().because(reason).sent(host_of(address), asked)).await;
        Ok(())
    }

    /// Gets the file at an address, or nothing if it is still the one that was seen before.
    pub(crate) async fn look(&self, address: &str, seen: &Seen) -> Result<Option<Found>> {
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static("text/calendar, */*;q=0.5"));
        let mut only_if = |name: HeaderName, value: &Option<String>| {
            if let Some(Ok(value)) = value.as_deref().map(HeaderValue::from_str) {
                headers.insert(name, value);
            }
        };
        only_if(IF_NONE_MATCH, &seen.tag);
        only_if(IF_MODIFIED_SINCE, &seen.modified);
        let told = |error: hub_internet::Problem| CalendarError::Invalid(error.to_string());
        let response = self.internet.get(address, headers).await.map_err(told)?;
        match response.status() {
            StatusCode::NOT_MODIFIED => return Ok(None),
            StatusCode::NOT_FOUND | StatusCode::GONE => return invalid("There is no calendar at this address"),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                return invalid("This address isn't public. Look for a secret or public address instead");
            }
            status if !status.is_success() => return invalid(format!("The server responded with {status}")),
            _ => {}
        }
        let header = |name| response.headers().get(name).and_then(|value| value.to_str().ok()).map(str::to_owned);
        let seen = Seen { tag: header(ETAG), modified: header(LAST_MODIFIED) };
        let body = hub_internet::read(response, LARGEST).await.map_err(told)?;
        let text = String::from_utf8_lossy(&body).into_owned();
        // A web page about a calendar is the most common mistake.
        if !text.trim_start_matches(['\u{feff}', ' ', '\r', '\n']).to_uppercase().starts_with("BEGIN:VCALENDAR") {
            return invalid("There is no calendar at this address. Calendar addresses usually end in .ics");
        }
        let zone = TimeZone::system();
        let zone = zone.iana_name().unwrap_or("UTC").to_owned();
        let read = tokio::task::spawn_blocking(move || ics::read(&text, Uuid::nil(), Uuid::nil(), &zone));
        let file = read.await.map_err(|_| CalendarError::Invalid("This calendar can't be read".into()))??;
        Ok(Some(Found { file, seen }))
    }
}

/// Makes a calendar say what its file says.
pub(crate) async fn take_over(
    store: &Store,
    linked: &Linked,
    calendar: Uuid,
    address: &str,
    found: Found,
) -> Result<()> {
    // Whoever keeps it does not decide when people here are reminded.
    let read = found.file.rows.into_iter().map(|row| Row { created_by: None, reminders: vec![], ..row }).collect();
    let changes = changes(calendar, store.events_of(calendar).await?, read);
    if !changes.is_empty() {
        linked.follow(&with_new(&changes, &found.file.attached)).await?;
        store.apply(changes).await?;
    }
    store.looked(calendar, address, Ok(&found.seen)).await
}

/// Addresses as people get them: `webcal://` is what calendar programs open, and is an ordinary web address.
pub(crate) fn tidy(address: &str) -> String {
    let address = address.trim();
    match address.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("webcal") || scheme.eq_ignore_ascii_case("webcals") => {
            format!("https://{rest}")
        }
        Some(_) => address.to_owned(),
        None => format!("https://{address}"),
    }
}

/// Whether a calendar can go on with other content. Events that people made must not disappear.
pub(crate) fn may_become(before: &CalendarContent, after: &CalendarContent) -> Result<()> {
    match (before, after) {
        (CalendarContent::Followed { .. } | CalendarContent::Connected { .. }, CalendarContent::Events) => Ok(()),
        // What it is connected to is not for the app to say.
        (CalendarContent::Connected { .. }, _) if before != after => {
            invalid("The type of a connected calendar can't be changed")
        }
        (CalendarContent::Shared { .. }, _) if before != after => {
            invalid("This calendar belongs to another home, so its type can't be changed")
        }
        _ if !before.has_events() && !after.has_events() => Ok(()),
        _ if std::mem::discriminant(before) == std::mem::discriminant(after) => Ok(()),
        _ => invalid("A calendar with events can't be turned into an automatic one, or the other way around"),
    }
}

/// The address a calendar has to be read from before it can be saved.
pub(crate) fn new_address<'a>(before: Option<&Calendar>, after: &'a CalendarContent) -> Option<&'a str> {
    let CalendarContent::Followed { address } = after else { return None };
    before.is_none_or(|calendar| calendar.details.content != *after).then_some(address)
}

/// What is the same event in the old and the new file: its name there, the occurrence it replaces, and which one it is
/// if there are several like that.
type Same = (String, Option<DateTime>, usize);

pub(crate) fn by_name(rows: Vec<Row>) -> Vec<(Same, Row)> {
    let names: HashMap<Uuid, Option<String>> = rows.iter().map(|row| (row.id, row.uid.clone())).collect();
    let mut count: HashMap<(String, Option<DateTime>), usize> = HashMap::new();
    let named = rows.into_iter().map(|row| {
        let series = row.series_id.and_then(|id| names.get(&id).cloned().flatten());
        let name = series.or_else(|| row.uid.clone()).unwrap_or_else(|| format!("{} {}", row.starts, row.title));
        let number = count.entry((name.clone(), row.original)).or_default();
        *number += 1;
        ((name, row.original, *number), row)
    });
    named.collect()
}

/// The least that has to change. Events keep their ids, and what people here connected to them.
pub(crate) fn changes(calendar: Uuid, stored: Vec<Row>, read: Vec<Row>) -> Vec<Change> {
    let mut stored: HashMap<Same, Row> = by_name(stored).into_iter().collect();
    let mut ids: HashMap<Uuid, Uuid> = HashMap::new();
    let mut changes = vec![];
    let (series, replaced): (Vec<_>, Vec<_>) = by_name(read).into_iter().partition(|(_, row)| row.series_id.is_none());
    for (name, row) in series.into_iter().chain(replaced) {
        let Ok(mut row) = checked(Row { calendar_id: calendar, ..row }) else {
            continue;
        };
        if let Some(series) = row.series_id {
            // Its series could not be read.
            let Some(kept) = ids.get(&series) else { continue };
            row.series_id = Some(*kept);
        }
        let read_as = row.id;
        let change = match stored.remove(&name) {
            Some(old) => {
                row = Row {
                    id: old.id,
                    version: old.version,
                    updated_at: old.updated_at,
                    created_by: old.created_by,
                    ..like(row, &old)
                };
                (row != old).then(|| Change::Update(row.clone()))
            }
            None => Some(Change::Add(row.clone())),
        };
        ids.insert(read_as, row.id);
        changes.extend(change);
    }
    // First, because a new event can have the place of one that is gone.
    changes.splice(0..0, stored.into_values().map(|row| Change::Delete(row.id)));
    changes
}

#[cfg(test)]
mod tests {
    use hub_protocol::calendar::{Participant, Reply};

    use super::*;

    fn file(events: &[&str]) -> Vec<Row> {
        let events: String = events.iter().map(|event| format!("BEGIN:VEVENT\r\n{event}\r\nEND:VEVENT\r\n")).collect();
        let text = format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{events}END:VCALENDAR\r\n");
        ics::read(&text, Uuid::nil(), Uuid::nil(), "Europe/Copenhagen").unwrap().rows
    }

    #[test]
    fn only_what_is_different_changes() {
        let training =
            "UID:a\r\nSUMMARY:Training\r\nDTSTART:20270504T160000Z\r\nDTEND:20270504T170000Z\r\nRRULE:FREQ=WEEKLY";
        let moved = "UID:a\r\nRECURRENCE-ID:20270511T160000Z\r\nSUMMARY:Training\r\nDTSTART:20270511T180000Z\r\nDTEND:20270511T190000Z";
        let game = "UID:b\r\nSUMMARY:Game\r\nDTSTART;VALUE=DATE:20270508";
        let home = Uuid::now_v7();
        let added = changes(home, vec![], file(&[training, moved, game]));
        let mut stored: Vec<Row> = added
            .into_iter()
            .map(|change| match change {
                Change::Add(row) => row,
                _ => panic!("nothing was there"),
            })
            .collect();
        assert_eq!(stored.len(), 3);
        assert!(stored.iter().all(|row| row.calendar_id == home));
        assert!(changes(home, stored.clone(), file(&[game, moved, training])).is_empty(), "the order means nothing");

        // Somebody at home goes to the game.
        let game_id = stored.iter().find(|row| row.title == "Game").unwrap().id;
        let people = vec![Participant { person: Uuid::now_v7(), reply: Reply::Yes }];
        stored.iter_mut().find(|row| row.id == game_id).unwrap().people = people.clone();
        let later = "UID:b\r\nSUMMARY:Final\r\nDTSTART;VALUE=DATE:20270509";
        let found = changes(home, stored.clone(), file(&[training, later]));
        let [Change::Delete(gone), Change::Update(game)] = &found[..] else { panic!("{} changes", found.len()) };
        assert_eq!(Some(*gone), stored.iter().find(|row| row.series_id.is_some()).map(|row| row.id));
        assert_eq!((game.id, game.title.as_str(), &game.people), (game_id, "Final", &people));
    }

    #[test]
    fn addresses_come_in_many_ways() {
        assert_eq!(tidy(" webcal://club.example/a.ics "), "https://club.example/a.ics");
        assert_eq!(tidy("club.example/a.ics"), "https://club.example/a.ics");
        assert_eq!(tidy("http://club.example/a.ics"), "http://club.example/a.ics");
    }
}
