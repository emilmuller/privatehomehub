//! Contacts who come to events.
//!
//! An event is for some people, and a contact for others. Only those who can see both get to know that the contact comes,
//! so neither of their databases says it, see [`hub_contacts::Ties`]. Everybody else sees the event without them, and a
//! change to it leaves them in.

use std::collections::{HashMap, HashSet};

use hub_contacts::{Tie, Ties, known_in};
use hub_home::Home;
use hub_live::To;
use hub_protocol::{
    Audience, Person,
    calendar::{Event, Guest, Reply},
    contacts::Contact,
};
use serde_json::json;
use sqlx::types::Json;
use uuid::Uuid;

use crate::{
    CalendarError, Calendars, Result, Stores, Viewer,
    store::{Change, Row, Store},
};

/// Who comes to an event from now on, and who does not any more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Coming {
    event: Uuid,
    add: Vec<Uuid>,
    remove: Vec<Uuid>,
}

impl Coming {
    /// Takes it back.
    pub fn back(self) -> Self {
        Self { add: self.remove, remove: self.add, ..self }
    }
}

/// Who can see something that says something about two things. Of two circles, nobody outside of the first.
fn both(one: Audience, other: Audience) -> Audience {
    match (one, other) {
        (Audience::Home, other) => other,
        (_, Audience::Private) => Audience::Private,
        (one, _) => one,
    }
}

/// Whoever comes every time also comes to those times that get an event of their own with these changes.
pub(crate) async fn come_along(ties: &Ties, changes: &[Change]) -> Result<()> {
    for change in changes {
        if let Change::Add(Row { id, series_id: Some(series), .. }) = change {
            ties.copy(*series, *id, true).await?;
        }
    }
    Ok(())
}

/// Somebody belongs to this home now, so the events in this database say themselves that they come.
pub async fn moved_in(home: &Home, person: &Person, comes_to: &[Tie]) -> Result<()> {
    if comes_to.is_empty() {
        return Ok(());
    }
    let things: Vec<Uuid> = comes_to.iter().map(|tie| tie.thing).collect();
    let here: Vec<Uuid> = sqlx::query_scalar("select id from events where id = any($1)")
        .bind(things)
        .fetch_all(&mut *home.connection().await?)
        .await?;
    if here.is_empty() {
        return Ok(());
    }
    home.ensure_person(person.id, &person.name).await?;
    for tie in comes_to.iter().filter(|tie| here.contains(&tie.thing)) {
        sqlx::query(
            "insert into links (from_id, relation, to_id, attributes) values ($1, 'attends', $2, $3)
             on conflict (from_id, relation, to_id) do nothing",
        )
        .bind(person.id)
        .bind(tie.thing)
        .bind(Json(json!({ "reply": tie.reply.unwrap_or(Reply::Waiting) })))
        .execute(&mut *home.connection().await?)
        .await?;
    }
    Ok(())
}

impl Stores {
    /// The contacts that whoever has these databases can see, or those of them with these ids.
    pub async fn contacts(&self, only: Option<&[Uuid]>) -> Result<Vec<Contact>> {
        let homes = self.all().map(|store| (store.audience, store.home().clone())).collect();
        Ok(known_in(homes, only).await?)
    }

    /// Who comes to these events, as far as whoever has these databases can see.
    pub async fn guests(&self, events: &[Uuid]) -> Result<HashMap<Uuid, Vec<Guest>>> {
        let mut ties = self.ties.to(events).await?;
        for store in self.all() {
            ties.extend(store.linked_contacts(events).await?);
        }
        let mut guests: HashMap<Uuid, Vec<Guest>> = HashMap::new();
        if ties.is_empty() {
            return Ok(guests);
        }
        let ids: Vec<Uuid> = ties.iter().map(|tie| tie.contact).collect();
        let known: HashMap<Uuid, Contact> =
            self.contacts(Some(&ids)).await?.into_iter().map(|contact| (contact.id, contact)).collect();
        for tie in ties {
            let Some(Contact { id, name, audience, .. }) = known.get(&tie.contact) else { continue };
            let there = guests.entry(tie.thing).or_default();
            if !there.iter().any(|guest| guest.contact == *id) {
                there.push(Guest {
                    reply: tie.reply,
                    invited_by: tie.invited_by,
                    ..Guest::new(*id, name.clone(), *audience)
                });
            }
        }
        Ok(guests)
    }

    /// These events the way whoever has these databases sees them.
    pub async fn shown(&self, rows: &[Row]) -> Result<Vec<Event>> {
        let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
        let mut guests = self.guests(&ids).await?;
        let shown = rows.iter().map(|row| {
            let mut event = row.event();
            event.details.guests = Some(guests.remove(&row.id).unwrap_or_default());
            event
        });
        Ok(shown.collect())
    }

    /// The event with this id in one of the databases.
    pub async fn shown_from(&self, store: &Store, id: Uuid) -> Result<Event> {
        let row = store.event(id).await?.ok_or(CalendarError::NotFound)?;
        self.shown(&[row]).await?.pop().ok_or(CalendarError::NotFound)
    }

    /// Events with somebody who has this in their name, in the same order as the databases.
    pub async fn events_with(&self, text: &str) -> Result<Vec<Row>> {
        let text = text.to_lowercase();
        let mut contacts = self.contacts(None).await?;
        contacts.retain(|contact| contact.name.to_lowercase().contains(&text));
        let ids: Vec<Uuid> = contacts.into_iter().map(|contact| contact.id).collect();
        let events: Vec<Uuid> = self.ties.of(&ids).await?.into_iter().map(|tie| tie.thing).collect();
        let mut found = Vec::new();
        if !events.is_empty() {
            for store in self.all() {
                found.extend(store.events(&events).await?);
            }
        }
        Ok(found)
    }

    /// What has to change so that exactly these come, out of those that whoever has these databases can see.
    pub async fn coming(&self, event: Uuid, wanted: &[Guest]) -> Result<Coming> {
        let there = self.guests(&[event]).await?.remove(&event).unwrap_or_default();
        let there: HashSet<Uuid> = there.into_iter().map(|guest| guest.contact).collect();
        let wanted: HashSet<Uuid> = wanted.iter().map(|guest| guest.contact).collect();
        let add: Vec<Uuid> = wanted.difference(&there).copied().collect();
        if !add.is_empty() && self.contacts(Some(&add)).await?.len() < add.len() {
            return Err(CalendarError::NotFound);
        }
        Ok(Coming { event, add, remove: there.difference(&wanted).copied().collect() })
    }

    /// Whoever comes to `from` comes to `to` as well, also those whom nobody here can see. `by` is the person who does it, and
    /// `is_part` whether `to` is one time of `from`.
    pub async fn bring_guests(&self, by: Uuid, from: Uuid, to: Uuid, is_part: bool) -> Result<()> {
        self.ties.copy(from, to, is_part).await?;
        for store in self.all() {
            let linked: Vec<Uuid> = store.linked_contacts(&[from]).await?.iter().map(|tie| tie.contact).collect();
            if !linked.is_empty() {
                self.ties.change(to, &linked, &[], by).await?;
            }
        }
        Ok(())
    }
}

impl Calendars {
    pub(crate) async fn let_come(&self, stores: &Stores, viewer: Viewer, coming: &Coming) -> Result<()> {
        let Coming { event, add, remove } = coming;
        if add.is_empty() && remove.is_empty() {
            return Ok(());
        }
        stores.ties.change(*event, add, remove, viewer.person).await?;
        for store in stores.all() {
            store.unlink_contacts(*event, remove).await?;
        }
        self.tell_of_guests(stores, viewer, *event, &[add.as_slice(), remove].concat()).await
    }

    /// The event itself is the same. Only the apps of those who can see the contacts hear that there is something new.
    async fn tell_of_guests(&self, stores: &Stores, viewer: Viewer, event: Uuid, contacts: &[Uuid]) -> Result<()> {
        let place = stores.event(event).await.map_or(Audience::Private, |(store, _)| store.audience);
        for contact in stores.contacts(Some(contacts)).await? {
            let to = match both(place, contact.audience) {
                Audience::Home => To::Everyone,
                Audience::Private => To::User(viewer.user),
                Audience::Circle(id) => To::User(id),
            };
            self.live.tell(to, "events");
        }
        Ok(())
    }

    /// What contacts said about coming to an event. `invited_by` is whoever asked them by mail.
    pub async fn note_reply(
        &self,
        viewer: Viewer,
        event: Uuid,
        contacts: &[Uuid],
        reply: Option<Reply>,
        invited_by: Option<Uuid>,
    ) -> Result<()> {
        let stores = self.stores(viewer).await?;
        // Those that the AI has linked have no tie yet.
        let linked = stores.guests(&[event]).await?.remove(&event).unwrap_or_default();
        let linked: Vec<Uuid> = linked.iter().map(|guest| guest.contact).filter(|id| contacts.contains(id)).collect();
        stores.ties.change(event, &linked, &[], viewer.person).await?;
        // What they say about all of it also counts for those times that are different.
        let mut all = vec![event];
        if let Ok((store, row)) = stores.event(event).await
            && row.repeat.is_some()
        {
            all.extend(store.exceptions(event).await?.into_iter().map(|row| row.id));
        }
        stores.ties.reply(&all, contacts, reply, invited_by).await?;
        self.tell_of_guests(&stores, viewer, event, contacts).await
    }

    /// Somebody at home knows whether a contact comes, such as from a phone call.
    pub async fn say_reply(&self, viewer: Viewer, event: Uuid, contact: Uuid, reply: Reply) -> Result<Guest> {
        let stores = self.stores(viewer).await?;
        stores.writable(stores.event(event).await?.1.calendar_id).await?;
        let guests = stores.guests(&[event]).await?.remove(&event).unwrap_or_default();
        let guest = guests.into_iter().find(|guest| guest.contact == contact).ok_or(CalendarError::NotFound)?;
        let reply = Some(reply).filter(|reply| *reply != Reply::Waiting || guest.invited_by.is_some());
        self.note_reply(viewer, event, &[contact], reply, guest.invited_by).await?;
        Ok(Guest { reply, ..guest })
    }

    /// The contact as a guest of this event, whether they come or not. The audience is who would see that they do.
    pub async fn guest(&self, viewer: Viewer, event: Uuid, contact: Uuid) -> Result<Guest> {
        let stores = self.stores(viewer).await?;
        let (store, _) = stores.event(event).await?;
        let contact = stores.contacts(Some(&[contact])).await?.pop().ok_or(CalendarError::NotFound)?;
        Ok(Guest::new(contact.id, contact.name, both(store.audience, contact.audience)))
    }

    /// Lets a contact come to an event, or not any more. Of one that repeats, it is every time.
    pub async fn invite(&self, viewer: Viewer, event: Uuid, contact: Uuid, comes: bool) -> Result<Guest> {
        let guest = self.guest(viewer, event, contact).await?;
        let stores = self.stores(viewer).await?;
        stores.writable(stores.event(event).await?.1.calendar_id).await?;
        let (add, remove) = if comes { (vec![contact], vec![]) } else { (vec![], vec![contact]) };
        self.let_come(&stores, viewer, &Coming { event, add, remove }).await?;
        Ok(guest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_those_who_see_both() {
        let (one, other) = (Audience::Circle(Uuid::from_u128(1)), Audience::Circle(Uuid::from_u128(2)));
        for (event, contact, seen_by) in [
            (Audience::Home, Audience::Home, Audience::Home),
            (Audience::Home, Audience::Private, Audience::Private),
            (Audience::Private, Audience::Home, Audience::Private),
            (Audience::Home, one, one),
            (one, Audience::Home, one),
            (one, Audience::Private, Audience::Private),
            (Audience::Private, one, Audience::Private),
            (one, other, one),
        ] {
            assert_eq!(both(event, contact), seen_by, "{event:?} and {contact:?}");
        }
    }
}
