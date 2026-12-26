//! What the search finds through contacts, for whoever can see them.

use futures::future::BoxFuture;
use hub_contacts::{Contacts, names};
use hub_index::{Across, Audience};
use uuid::Uuid;

/// Says which events and other things a contact belongs to.
pub struct ThroughContacts(pub Contacts);

impl ThroughContacts {
    /// Those on this shelf and what they are called.
    async fn on(&self, shelf: Audience) -> anyhow::Result<Vec<(Uuid, String)>> {
        let owner = match shelf {
            Audience::Home => None,
            Audience::Own(id) => Some(id),
        };
        Ok(self.0.names(owner).await?)
    }
}

impl Across for ThroughContacts {
    fn belong_to<'a>(&'a self, shelf: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Uuid>>> {
        Box::pin(async move {
            let ties = self.0.ties().of(ids).await?;
            if ties.is_empty() {
                return Ok(Vec::new());
            }
            let known = self.on(shelf).await?;
            let is_known = |contact| known.iter().any(|(id, _)| *id == contact);
            Ok(ties.into_iter().filter(|tie| is_known(tie.contact)).map(|tie| tie.thing).collect())
        })
    }

    fn named<'a>(&'a self, shelves: &'a [Audience], text: &'a str) -> BoxFuture<'a, anyhow::Result<Vec<Uuid>>> {
        Box::pin(async move {
            let mut known = Vec::new();
            for shelf in shelves {
                known.extend(self.on(*shelf).await?);
            }
            let (named, _) = names::named(&names::words(text), &known);
            let ties = self.0.ties().of(&named.concat()).await?;
            // Everybody whom the text names has to be there.
            let mut things: Option<Vec<Uuid>> = None;
            for same in &named {
                let theirs = ties.iter().filter(|tie| same.contains(&tie.contact)).map(|tie| tie.thing);
                things = Some(match things {
                    None => theirs.collect(),
                    Some(before) => theirs.filter(|thing| before.contains(thing)).collect(),
                });
            }
            Ok(things.unwrap_or_default())
        })
    }
}
