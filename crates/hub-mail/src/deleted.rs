//! Labels, rules and templates that somebody deleted. They can restore them for some time, see [`hub_postgres::trash`].
//!
//! Mail itself has the trash of its mailbox, and drafts have a list of their own.

use futures::future::BoxFuture;
use hub_changes::{Trash, Viewer};
use hub_postgres::trash::{self, Thrown};
use hub_protocol::{changes::CHANGES, mail::MAIL};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{Mail, MailError, Reader, Result, store::Store};

/// What they are called in the trash.
pub(crate) const LABEL: &str = "label";
pub(crate) const RULE: &str = "rule";
pub(crate) const TEMPLATE: &str = "template";

impl Store {
    /// A rule or a template, which nothing else knows. False if it is not in the trash any more, or if the mailbox that it
    /// was for is gone.
    async fn restore(&self, id: Uuid, by: Uuid) -> Result<bool> {
        let mut tx = self.pool.begin().await?;
        match trash::restore(&mut tx, id, by).await {
            Ok(Some(_)) => tx.commit().await?,
            Ok(None) | Err(sqlx::Error::RowNotFound) => return Ok(false),
            Err(error) => return Err(error.into()),
        }
        Ok(true)
    }
}

impl Trash for Mail {
    fn databases(&self, viewer: Viewer) -> BoxFuture<'_, anyhow::Result<Vec<PgPool>>> {
        Box::pin(async move {
            Ok(match self.is_used_by(viewer.user) {
                true => vec![self.store(viewer.user).await?.pool],
                false => vec![],
            })
        })
    }

    fn restore(&self, viewer: Viewer, thing: Thrown) -> BoxFuture<'_, anyhow::Result<bool>> {
        Box::pin(async move {
            let store = self.store(viewer.user).await?;
            let is_back = match &*thing.kind {
                LABEL => {
                    let mailboxes = store.restore_label(&thing, viewer.person).await?;
                    self.wake(mailboxes.as_deref().unwrap_or_default());
                    mailboxes.is_some()
                }
                _ => store.restore(thing.id, viewer.person).await?,
            };
            self.tell(viewer.user, MAIL);
            self.tell(viewer.user, CHANGES);
            Ok(is_back)
        })
    }

    fn delete(&self, viewer: Viewer, thing: Thrown) -> BoxFuture<'_, anyhow::Result<bool>> {
        Box::pin(async move {
            // Whoever does it again does so themselves, also if it was the assistant the first time.
            let reader = Reader { user: viewer.user, person: viewer.person, is_assistant: false };
            let deleted = match &*thing.kind {
                LABEL => self.remove_label(reader, thing.id).await,
                RULE => self.remove_rule(reader, thing.id).await,
                TEMPLATE => self.remove_template(reader, thing.id).await,
                _ => return Ok(false),
            };
            match deleted {
                Ok(_) => Ok(true),
                Err(MailError::NotFound) => Ok(false),
                Err(error) => Err(error.into()),
            }
        })
    }
}
