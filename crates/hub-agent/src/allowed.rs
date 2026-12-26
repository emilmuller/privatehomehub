//! Keeps what people allow on pages with what they allow the assistant, so that the settings have all of it in one place.

use std::sync::{Arc, Weak};

use anyhow::Context;
use futures::future::BoxFuture;
use hub_screens::Permissions;
use uuid::Uuid;

use crate::{Agents, Inner};

struct InTheBooks(Weak<Inner>);

impl Agents {
    /// What this person allows on pages, for the part of the hub that shows them.
    pub fn permissions(&self) -> Arc<dyn Permissions> {
        Arc::new(InTheBooks(Arc::downgrade(&self.0)))
    }
}

impl Permissions for InTheBooks {
    fn beginning_with<'a>(
        &'a self,
        user: Uuid,
        person: Uuid,
        start: &'a str,
    ) -> BoxFuture<'a, anyhow::Result<Vec<String>>> {
        Box::pin(async move {
            let Some(inner) = self.0.upgrade() else { return Ok(vec![]) };
            // Somebody who has never used the assistant has allowed nothing.
            if !inner.books.is_there(user).await? {
                return Ok(vec![]);
            }
            Ok(Agents(inner).account(user, person).await?.books.allowed_beginning_with(start).await?)
        })
    }

    fn allow(&self, user: Uuid, person: Uuid, key: String) -> BoxFuture<'_, anyhow::Result<()>> {
        Box::pin(async move {
            let agents = Agents(self.0.upgrade().context("The hub is being switched off")?);
            Ok(agents.account(user, person).await?.books.allow(&key, None).await?)
        })
    }
}
