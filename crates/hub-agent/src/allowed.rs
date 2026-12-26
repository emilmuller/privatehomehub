//! Keeps what people allow on pages with what they allow the assistant, so that the settings have all of it in one place,
//! and what programs on their devices want to find again.

use std::sync::{Arc, Weak};

use anyhow::Context;
use futures::future::BoxFuture;
use hub_protocol::screens::Keep;
use hub_screens::{Personal, Programs};
use uuid::Uuid;

use crate::{Agents, Inner};

struct InTheBooks(Weak<Inner>);

impl Agents {
    /// What the hub keeps about pages for one person alone, for the part of it that shows them.
    pub fn personal(&self) -> Arc<dyn Personal> {
        Arc::new(InTheBooks(Arc::downgrade(&self.0)))
    }
}

impl Personal for InTheBooks {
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

    fn kept<'a>(&'a self, user: Uuid, person: Uuid, on: &'a str) -> BoxFuture<'a, anyhow::Result<Programs>> {
        Box::pin(async move {
            let Some(inner) = self.0.upgrade() else { return Ok(Programs::new()) };
            if !inner.books.is_there(user).await? {
                return Ok(Programs::new());
            }
            Ok(Agents(inner).account(user, person).await?.books.kept_by_programs(on).await?)
        })
    }

    fn keep(&self, user: Uuid, person: Uuid, on: String, keep: Keep) -> BoxFuture<'_, anyhow::Result<()>> {
        Box::pin(async move {
            let agents = Agents(self.0.upgrade().context("The hub is being switched off")?);
            Ok(agents.account(user, person).await?.books.keep_for_program(&on, &keep).await?)
        })
    }
}
