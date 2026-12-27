//! Shows a contact to other people at home, the way everything else is shared.

use futures::future::BoxFuture;
use hub_home::Asking;
use hub_homes::{HomesError, Shareable, Sharer, Thing};
use hub_protocol::{Audience, homes::CONTACTS};

use crate::{Contacts, ContactsError};

fn asking(sharer: Sharer) -> Asking {
    Asking { user: sharer.account, person: sharer.person }
}

impl Shareable for Contacts {
    fn area(&self) -> &'static str {
        CONTACTS
    }

    fn thing<'a>(&'a self, sharer: Sharer, item: &'a str) -> BoxFuture<'a, anyhow::Result<Option<Thing>>> {
        Box::pin(async move {
            let Ok(id) = item.parse() else { return Ok(None) };
            let found = self.find(asking(sharer), id).await?;
            Ok(found.map(|(_, contact)| Thing {
                name: contact.name,
                icon: None,
                ways: vec![],
                audience: contact.audience,
                can_move: true,
                state: String::new(),
                shows: vec![],
            }))
        })
    }

    fn why_stays<'a>(&'a self, sharer: Sharer, item: &'a str) -> BoxFuture<'a, anyhow::Result<Option<String>>> {
        Box::pin(async move {
            let Ok(id) = item.parse() else { return Ok(None) };
            Ok(Contacts::why_stays(self, asking(sharer), id).await?.map(str::to_owned))
        })
    }

    fn show_to<'a>(
        &'a self,
        sharer: Sharer,
        item: &'a str,
        audience: Audience,
    ) -> BoxFuture<'a, hub_homes::Result<()>> {
        Box::pin(async move {
            let id = item.parse().map_err(|_| HomesError::NotFound)?;
            Contacts::show_to(self, asking(sharer), id, audience).await.map_err(|error| match error {
                ContactsError::NotFound => HomesError::NotFound,
                ContactsError::Home(hub_home::HomeError::Stays(why)) => HomesError::Refused(why),
                other => HomesError::Thing(other.into()),
            })
        })
    }
}
