//! Mail among everything else that can be found in the hub. Each mail is one thing, on the shelf of its owner.

use futures::future::BoxFuture;
use hub_index::{Audience, Source};
use hub_protocol::mail::Party;
use hub_search::{Key, Part, Thing};
use uuid::Uuid;

use crate::{
    Mail, Result,
    store::{MailRow, Store},
    text,
};

/// Never changes, because the index remembers it.
pub(crate) const SOURCE: &str = "mail";
/// A mail stays what it was when it came. Another number has all of them read again, after a change to [`thing`].
const VERSION: u64 = 1;

fn names(parties: &[Party]) -> String {
    parties.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
}

fn thing(mail: MailRow) -> Thing {
    let to: Vec<Party> = mail.receivers.0.into_iter().chain(mail.copied.0).collect();
    let files: Vec<&str> = mail.files.0.iter().map(|file| file.name.as_str()).collect();
    let named = |name: &str, text: String| Part { name: Some(name.into()), text, ..Part::default() };
    let parts = [text::only_words(&mail.body).into(), named("To", names(&to)), named("Files", files.join(", "))];
    Thing {
        key: Key::new(SOURCE, mail.id),
        version: VERSION,
        kind: "mail".into(),
        title: mail.subject,
        within: mail.sender.to_string(),
        parts: parts.into_iter().filter(|part: &Part| !part.text.is_empty()).collect(),
        at: Some(mail.at.to_jiff()),
        labels: vec![],
    }
}

impl Mail {
    /// The mail of these people, if they are one person and have a mailbox. There is none in chats and in the home.
    async fn shelf(&self, audience: Audience) -> Result<Option<Store>> {
        match audience {
            Audience::Own(user) if self.is_used_by(user) => Ok(Some(self.store(user).await?)),
            _ => Ok(None),
        }
    }

    /// Tells the index what came, went or was thrown away since the last time.
    pub(crate) fn tell_index(&self, user: Uuid) {
        let this = self.clone();
        tokio::spawn(async move {
            let changed = async { this.store(user).await?.take_changes().await };
            match changed.await {
                Ok(mails) if mails.is_empty() => {}
                Ok(mails) => this.0.setup.index.changed(SOURCE, Audience::Own(user), mails),
                Err(error) => tracing::warn!("Cannot say which mail is new: {error}"),
            }
        });
    }
}

impl Source for Mail {
    fn name(&self) -> &'static str {
        SOURCE
    }

    fn list(&self, audience: Audience) -> BoxFuture<'_, anyhow::Result<Vec<(Uuid, u64)>>> {
        Box::pin(async move {
            let Some(store) = self.shelf(audience).await? else { return Ok(vec![]) };
            Ok(store.findable().await?.into_iter().map(|id| (id, VERSION)).collect())
        })
    }

    fn read<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Thing>>> {
        Box::pin(async move {
            let Some(store) = self.shelf(audience).await? else { return Ok(vec![]) };
            Ok(store.findable_mails(ids).await?.into_iter().map(thing).collect())
        })
    }

    fn still_there<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Uuid>>> {
        Box::pin(async move {
            let Some(store) = self.shelf(audience).await? else { return Ok(vec![]) };
            Ok(store.still_findable(ids).await?)
        })
    }
}
