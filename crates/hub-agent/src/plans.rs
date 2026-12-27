//! Subscriptions that people have with a provider: somebody signs in once, and their plan then pays for their own AI.
//!
//! It is a [`PartOfHub`] like mail and the calendars, so signing in, signing in again and signing out work the same.

use hub_accounts::{Account, Answer, Error, Kept, Knows, PartOfHub, Refused, Result, Who};
use hub_protocol::{
    accounts::{Part, PartInUse, PartState, Places},
    ai::{Absence, AiEvent},
};
use reqwest::Url;

use crate::Agents;

/// For [`Account::used_for`].
const PART: &str = "models";

pub fn is_plan(account: &Account) -> bool {
    account.used_for::<bool>(PART)
}

impl PartOfHub for Agents {
    fn part(&self) -> Part {
        Part::Models
    }

    fn is_in(&self, account: &Account) -> bool {
        is_plan(account)
    }

    /// Nobody has to say where models are, because people only sign in where the hub knows it.
    fn finds<'a>(&'a self, _: &'a str) -> Answer<'a, Knows> {
        Box::pin(async { Knows::Place })
    }

    fn try_in<'a>(&'a self, _: &'a Account, _: &'a Places) -> Answer<'a, Result<Kept, Refused>> {
        Box::pin(async { Ok(Kept::new(PART, &true)) })
    }

    /// Sets up the provider. They still have to choose a model.
    fn begin<'a>(&'a self, who: Who, account: &'a Account) -> Answer<'a, Result<()>> {
        Box::pin(async move {
            let service = self.0.shared.own.service_of(account);
            self.change_plans(who, |own| own.connect(account, &service)).await
        })
    }

    fn leave(&self, account: &mut Account) {
        account.use_no_more_for(PART);
    }

    fn end<'a>(&'a self, who: Who, account: &'a Account) -> Answer<'a, Result<()>> {
        Box::pin(self.change_plans(who, |own| own.disconnect(account.id)))
    }

    fn goes<'a>(&'a self, who: Who, account: &'a Account) -> Answer<'a, Result<PartInUse>> {
        Box::pin(async move {
            let shared = &self.0.shared;
            let own = self.account(who.user, who.person).await.map_err(here)?.own.clone();
            let provider = own.and_then(|own| own.provider_with(account.id)).map(|provider| provider.name);
            let troubles = shared.standins.troubles(Some(who.person));
            let trouble =
                troubles.into_iter().find(|trouble| trouble.provider.is_some() && trouble.provider == provider);
            let state = match trouble {
                Some(trouble) if trouble.why == Absence::SignedOut => PartState::SignIn { reason: trouble.message },
                Some(trouble) => PartState::Trouble { reason: trouble.message },
                None => PartState::Current { synced: None },
            };
            let place = shared.own.place_of(account).and_then(|place| Url::parse(&place).ok());
            let server = place.and_then(|place| place.host_str().map(str::to_owned));
            Ok(PartInUse { part: Part::Models, servers: server.into_iter().collect(), names: vec![], state })
        })
    }
}

impl Agents {
    async fn change_plans(&self, who: Who, change: impl FnOnce(&crate::own::Own) -> Result<(), String>) -> Result<()> {
        let account = self.account(who.user, who.person).await.map_err(here)?;
        let Some(own) = &account.own else { return Err(Error::NotFound) };
        change(own).map_err(Error::Invalid)?;
        account.hub.standins.forget(Some(who.person));
        account.go_on().await.map_err(here)?;
        account.models_changed(AiEvent::Reload);
        Ok(())
    }
}

fn here(error: impl std::fmt::Display) -> Error {
    Error::Here(error.to_string())
}
