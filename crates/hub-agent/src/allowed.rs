//! What pages get from the assistant of whoever looks: everything that it can do for them, see [`crate::presses`], and a place
//! for what belongs to them alone. What they allow on pages is kept with what they allow the assistant, so that the settings
//! have all of it in one place, and so is what programs on their devices want to find again.

use std::sync::{Arc, Weak};

use anyhow::Context;
use futures::future::BoxFuture;
use hub_home::Asking;
use hub_protocol::{
    Audience,
    screens::{Keep, Question},
};
use hub_screens::{AskedOfApp, Found, OnThePage, Personal, Programs, Uses};
use uuid::Uuid;

use crate::{
    Agents, Inner,
    presses::{Place, Presses, Whose},
};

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
            Ok(agents.account(user, person).await?.allow(&key, None).await?)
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

    fn uses(&self, asking: Option<Asking>, page: OnThePage) -> Box<dyn Uses> {
        Box::new(OfAPage { agents: self.0.clone(), asking, page })
    }
}

/// What a page can do with the app. Most pages never ask for anything, so the assistant is only looked up when one does.
struct OfAPage {
    agents: Weak<Inner>,
    /// Nobody if the hub only reads it as text.
    asking: Option<Asking>,
    page: OnThePage,
}

impl OfAPage {
    async fn presses(&self) -> Result<Presses<'static>, String> {
        let agents = Agents(self.agents.upgrade().ok_or("The hub is being switched off")?);
        let account = match self.asking {
            Some(Asking { user, person }) => agents.account(user, person).await,
            None => agents.keeper().await,
        };
        let account = account.map_err(|error| error.to_string())?;
        let OnThePage { version, name, audience, agreed, is_preview } = &self.page;
        let whose = match (self.asking, audience) {
            (None, _) => Whose::Nobodys,
            (Some(_), Audience::Private) => Whose::Theirs,
            (Some(_), _) => Whose::Shared,
        };
        let place = Place {
            on: blake3::hash(version.as_bytes()).to_hex()[..32].to_owned(),
            name: name.clone(),
            whose,
            is_preview: *is_preview,
            agreed: agreed.clone(),
        };
        Ok(Presses::new(account, None, place))
    }
}

impl Uses for OfAPage {
    fn look<'a>(&'a self, asked: &'a AskedOfApp) -> BoxFuture<'a, Result<Found, String>> {
        Box::pin(async { self.presses().await?.look(asked).await })
    }

    fn question<'a>(&'a self, all: &'a [AskedOfApp]) -> BoxFuture<'a, Result<Option<Question>, String>> {
        Box::pin(async { self.presses().await?.question(all).await })
    }

    fn go<'a>(&'a self, asked: &'a AskedOfApp) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async { self.presses().await?.go(asked).await })
    }
}
