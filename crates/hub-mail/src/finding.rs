//! Mail among everything else that can be found in the hub. Each mail is one thing, on the shelf of its owner.

use futures::future::BoxFuture;
use hub_index::{Audience, HIDDEN, OUTSIDE, Source};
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
const VERSION: u64 = 2;

/// A mail stays what it was when it came. Only that the person wrote it can turn out later, and they can hide it from the
/// assistant.
fn version(is_mine: bool, is_hidden: bool) -> u64 {
    4 * VERSION + 2 * u64::from(is_hidden) + u64::from(is_mine)
}

fn names(parties: &[Party]) -> String {
    parties.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
}

fn thing(mail: MailRow, is_hidden: bool) -> Thing {
    let to: Vec<Party> = mail.receivers.0.into_iter().chain(mail.copied.0).collect();
    let files: Vec<&str> = mail.files.0.iter().map(|file| file.name.as_str()).collect();
    let named = |name: &str, text: String| Part { name: Some(name.into()), text, ..Part::default() };
    let body = Part::from(text::only_words(&mail.body));
    // A mail without a text means what its subject says, and that is read with who got it.
    let to = Part { only_words: !body.text.is_empty(), ..named("To", names(&to)) };
    let parts = [body, to, named("Files", files.join(", "))];
    // That somebody at home wrote it is only what the mail says, unless it is the person who has it.
    let labels = [(!mail.is_mine, OUTSIDE), (is_hidden, HIDDEN)];
    Thing {
        key: Key::new(SOURCE, mail.id),
        version: version(mail.is_mine, is_hidden),
        kind: "mail".into(),
        title: mail.subject,
        within: mail.sender.to_string(),
        parts: parts.into_iter().filter(|part: &Part| !part.text.is_empty()).collect(),
        at: Some(mail.at.to_jiff()),
        labels: labels.into_iter().filter(|(has, _)| *has).map(|(_, label)| label.into()).collect(),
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
                Ok(mails) => {
                    let (new, old): (Vec<_>, Vec<_>) = mails.into_iter().partition(|(_, is_news)| *is_news);
                    let ids = |mails: Vec<(Uuid, bool)>| mails.into_iter().map(|(id, _)| id);
                    let (index, audience) = (&this.0.setup.index, Audience::Own(user));
                    index.changed(SOURCE, audience, ids(new));
                    index.brought(SOURCE, audience, ids(old));
                }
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
            let all = store.findable().await?.into_iter();
            Ok(all.map(|(id, is_mine, is_hidden)| (id, version(is_mine, is_hidden))).collect())
        })
    }

    fn read<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Thing>>> {
        Box::pin(async move {
            let Some(store) = self.shelf(audience).await? else { return Ok(vec![]) };
            let hidden = store.hidden(ids).await?;
            let mails = store.findable_mails(ids).await?.into_iter();
            Ok(mails
                .map(|mail| (hidden.contains(&mail.id), mail))
                .map(|(is_hidden, mail)| thing(mail, is_hidden))
                .collect())
        })
    }

    fn still_there<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Uuid>>> {
        Box::pin(async move {
            let Some(store) = self.shelf(audience).await? else { return Ok(vec![]) };
            Ok(store.still_findable(ids).await?)
        })
    }

    fn hidden<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Uuid>>> {
        Box::pin(async move {
            let Some(store) = self.shelf(audience).await? else { return Ok(vec![]) };
            Ok(store.hidden(ids).await?.into_iter().collect())
        })
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::mail::MailFile;
    use jiff_sqlx::ToSqlx;
    use sqlx::types::Json;

    use super::*;

    fn mail(is_mine: bool, is_hidden: bool) -> Thing {
        let party = |name: &str| Party::new(name, format!("{name}@post.example"));
        let file = MailFile { index: 0, name: "Boots.pdf".into(), mime: "application/pdf".into(), size: 1 };
        let mail = MailRow {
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
            is_designed: false,
            unsubscribe: None,
            is_automatic: false,
            is_mine,
            seen: true,
            flagged: false,
            thread: Uuid::nil(),
            doubts: Json(vec![]),
            is_vouched: false,
            is_proven: None,
        };
        thing(mail, is_hidden)
    }

    #[test]
    fn only_what_the_person_wrote_is_not_from_outside() {
        let (own, other, hidden) = (mail(true, false), mail(false, false), mail(false, true));
        assert!(own.labels.is_empty());
        assert_eq!(other.labels, [OUTSIDE]);
        assert_eq!(hidden.labels, [OUTSIDE, HIDDEN]);
        // The index only reads something again when its number is another one.
        assert!(own.version != other.version && other.version != hidden.version && hidden.version != own.version);
    }
}
