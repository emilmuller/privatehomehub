//! Mail among everything else that can be found in the hub. Each mail is one thing, on the shelf of its owner.

use futures::future::BoxFuture;
use hub_index::{Audience, OUTSIDE, Source};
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
/// Another number has all mails read again, after a change to [`thing`].
const VERSION: u64 = 1;

/// A mail stays what it was when it came. Only that the person wrote it can turn out later.
fn version(is_mine: bool) -> u64 {
    2 * VERSION + u64::from(is_mine)
}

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
        version: version(mail.is_mine),
        kind: "mail".into(),
        title: mail.subject,
        within: mail.sender.to_string(),
        parts: parts.into_iter().filter(|part: &Part| !part.text.is_empty()).collect(),
        at: Some(mail.at.to_jiff()),
        // That somebody at home wrote it is only what the mail says, unless it is the person who has it.
        labels: if mail.is_mine { vec![] } else { vec![OUTSIDE.into()] },
        with: vec![mail.mailbox],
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
            Ok(store.findable().await?.into_iter().map(|(id, is_mine)| (id, version(is_mine))).collect())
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

#[cfg(test)]
mod tests {
    use hub_protocol::mail::MailFile;
    use jiff_sqlx::ToSqlx;
    use sqlx::types::Json;

    use super::*;

    fn mail(is_mine: bool) -> Thing {
        let party = |name: &str| Party { name: name.into(), address: format!("{name}@post.example") };
        let file = MailFile { index: 0, name: "Boots.pdf".into(), mime: "application/pdf".into(), size: 1 };
        thing(MailRow {
            id: Uuid::nil(),
            mailbox: Uuid::nil(),
            message_id: "one@post.example".into(),
            refs: vec![],
            sender: Json(party("emil")),
            receivers: Json(vec![party("kari")]),
            copied: Json(vec![]),
            reply_to: Json(vec![]),
            subject: "Boots".into(),
            at: jiff::Timestamp::UNIX_EPOCH.to_sqlx(),
            body: "Do we need **new** ones?".into(),
            quoted: "Earlier".into(),
            files: Json(vec![file]),
            has_page: false,
            unsubscribe: None,
            is_mine,
            seen: true,
            flagged: false,
        })
    }

    #[test]
    fn only_what_the_person_wrote_is_not_from_outside() {
        let (own, other) = (mail(true), mail(false));
        assert!(own.labels.is_empty());
        assert_eq!(other.labels, [OUTSIDE]);
        // The index only reads something again when its number is another one.
        assert_ne!(own.version, other.version);
        assert_eq!((own.version, other.version), (version(true), version(false)));
    }
}
