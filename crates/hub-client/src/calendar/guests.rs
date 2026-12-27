//! Tells the guests of an event about it by email. One change can be about several events, because a part of an event that
//! repeats becomes an event of its own.

use hub_protocol::mail::{EventGuest, GuestList, TellGuests};
use uuid::Uuid;

use crate::{Error, Session};

impl Session {
    /// Tells the guests of all these events, and says who gets an email now.
    pub async fn tell_all_guests(&self, events: &[Uuid], how: &TellGuests) -> Result<Vec<EventGuest>, Error> {
        let mut told: Vec<EventGuest> = vec![];
        for event in events {
            // An event can be over, or somebody else invites its guests.
            let is_open = |list: &GuestList| list.host.is_none() && !list.is_over;
            if !self.guests_if_any(*event).await?.is_some_and(|list| is_open(&list)) {
                continue;
            }
            let list = self.tell_guests(*event, how).await?;
            for guest in list.guests.into_iter().filter(|guest| guest.is_on_its_way) {
                if !told.iter().any(|one| (one.contact, one.news) == (guest.contact, guest.news)) {
                    told.push(guest);
                }
            }
        }
        Ok(told)
    }

    /// Stops all of it that has not gone out yet.
    pub async fn stop_telling_all(&self, events: &[Uuid]) -> Result<(), Error> {
        let (mut stopped, mut is_any) = (Ok(()), false);
        // The last one is a part of the others, which stop along with it.
        for event in events.iter().rev() {
            match self.stop_telling(*event).await {
                Ok(_) => is_any = true,
                Err(error) => stopped = stopped.and(Err(error)),
            }
        }
        if is_any { Ok(()) } else { stopped }
    }

    /// What the guests of these events know that is wrong now.
    pub async fn outdated_guests(&self, events: &[Uuid]) -> Result<Vec<GuestList>, Error> {
        let mut lists = vec![];
        for event in events {
            lists.extend(self.guests_if_any(*event).await?.filter(GuestList::is_outdated));
        }
        Ok(lists)
    }

    /// None if nobody was ever invited to it, and it is gone.
    async fn guests_if_any(&self, event: Uuid) -> Result<Option<GuestList>, Error> {
        match self.guest_list(event).await {
            Ok(list) => Ok(Some(list)),
            Err(error) if error.is_not_found() => Ok(None),
            Err(error) => Err(error),
        }
    }
}
