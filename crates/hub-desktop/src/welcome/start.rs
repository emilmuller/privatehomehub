//! Finds out where somebody stands, before showing them anything.

use std::{path::PathBuf, pin::pin, sync::Arc, time::Duration};

use futures::future::{Either, select};
use hub_client::{
    Error, Hub, SavedSession, Session,
    passkey::Authenticator,
    protocol::{HubKey, HubLink, LinkDetails, LinkPurpose, Me},
};
use uuid::Uuid;

use crate::remember::Known;

pub enum Start {
    /// No password needed.
    Inside(Session, Me),
    /// A new hub on this computer waits for its owner.
    SetUp(Hub, HubLink, LinkDetails),
    SignIn(Hub),
    /// The hub no longer knows this device.
    SignedOut(Hub),
    Unreachable(Again, Error),
    /// Never met a hub before.
    Find,
}

/// What to try once more when a hub does not answer.
#[derive(Clone)]
pub enum Again {
    Session(Box<SavedSession>),
    /// The hub of somebody who used this computer before.
    Hub(Box<Known>),
}

impl Again {
    pub fn hub(&self) -> HubKey {
        match self {
            Self::Session(saved) => saved.hub_key(),
            Self::Hub(known) => known.person.hub.key,
        }
    }
}

/// Whether this hub may be the one that is installed on this very computer.
pub fn may_be_here(hub: HubKey) -> bool {
    hub_client::local_hub().is_none_or(|here| here == hub)
}

/// `last` is who used this computer last.
pub async fn find_out(last: Option<Known>) -> Start {
    if let Some(last) = last {
        return try_again(Again::Hub(last.into())).await;
    }
    if let Some(new) = new_here().await {
        return new;
    }
    // Perhaps the hub runs on this very computer. If it takes its time, it turns up among those on the network.
    match tokio::time::timeout(Duration::from_millis(400), Hub::find("localhost")).await {
        Ok(Ok(hub)) if hub.info().claimed => Start::SignIn(hub),
        _ => Start::Find,
    }
}

/// A new hub on this very computer that waits for its owner.
pub async fn new_here() -> Option<Start> {
    let link = hub_client::local_setup_link()?;
    let hub = Hub::from_link(&link).await.ok()?;
    let details = hub.inspect(&link).await.ok()?;
    (details.purpose == LinkPurpose::Claim).then_some(Start::SetUp(hub, link, details))
}

pub async fn try_again(again: Again) -> Start {
    match &again {
        Again::Session(saved) => {
            let session = match Session::restore(SavedSession::clone(saved)).await {
                Ok(session) => session,
                Err(error) => return Start::Unreachable(again, error),
            };
            match session.me().await {
                Ok(me) => Start::Inside(session, me),
                Err(error) if error.is_signed_out() => Start::SignedOut(session.hub().clone()),
                Err(error) => Start::Unreachable(again, error),
            }
        }
        Again::Hub(known) => match Hub::find_again(&known.person.hub, known.saved.as_ref()).await {
            Ok(hub) => Start::SignIn(hub),
            Err(error) => Start::Unreachable(again, error),
        },
    }
}

/// How long the hub gets to answer until somebody can go on with what this computer kept.
const PATIENCE: Duration = Duration::from_secs(4);

/// Somebody who stays signed in comes back. While the hub cannot be reached, they come in to the copies in this folder.
pub async fn come_back(saved: SavedSession, copies: Option<PathBuf>) -> Start {
    let offline = async || {
        // Whoever has their hub on this very computer can start it, which helps them more.
        if hub_setup::sleeps() && may_be_here(saved.hub_key()) {
            return None;
        }
        let session = Session::restore_offline(saved.clone(), copies?)?;
        let me = session.me().await.ok()?;
        Some(Start::Inside(session, me))
    };
    let answer = pin!(try_again(Again::Session(saved.clone().into())));
    match select(answer, pin!(tokio::time::sleep(PATIENCE))).await {
        Either::Left((gone @ Start::Unreachable(_, Error::Unreachable), _)) => offline().await.unwrap_or(gone),
        Either::Left((start, _)) => start,
        Either::Right(((), answer)) => match offline().await {
            Some(start) => start,
            None => answer.await,
        },
    }
}

/// `saved` is what this device kept of the same user. The hub then knows that it is the same device as last time.
pub async fn sign_in(
    hub: &Hub,
    saved: Option<SavedSession>,
    username: &str,
    password: &str,
) -> Result<(Session, Me), Error> {
    let session = match saved {
        Some(saved) => hub.sign_in_again(&saved, password).await?,
        None => hub.sign_in(username, password).await?,
    };
    let me = session.me().await?;
    Ok((session, me))
}

/// The same with the code that they chose on this computer.
pub async fn with_code(hub: &Hub, saved: &SavedSession, code: &str) -> Result<(Session, Me), Error> {
    let session = hub.sign_in_with_code(saved, code).await?;
    let me = session.me().await?;
    Ok((session, me))
}

/// The same with a passkey, of `who` if that is clear already. `known` is what this device kept of everybody.
pub async fn with_passkey(
    hub: &Hub,
    keeper: Arc<dyn Authenticator>,
    known: Vec<(Uuid, SavedSession)>,
    who: Option<Uuid>,
) -> Result<(Session, Me), Error> {
    let session = hub.sign_in_with_passkey(keeper, &known, who).await?;
    let me = session.me().await?;
    Ok((session, me))
}
