//! Finds out where the user stands when the app starts, before showing anything.

use std::time::Duration;

use hub_client::{
    Error, Hub, KnownHub, SavedSession, Session,
    protocol::{HubLink, LinkDetails, LinkPurpose, Me},
};

use crate::remember::LastHub;

pub enum Start {
    /// Signed in already.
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
    Session(SavedSession),
    Hub(KnownHub),
}

pub async fn find_out(saved: Option<SavedSession>, last: Option<LastHub>) -> Start {
    if let Some(saved) = saved {
        return try_again(Again::Session(saved)).await;
    }
    if let Some(link) = hub_client::local_setup_link()
        && let Ok(hub) = Hub::from_link(&link).await
        && let Ok(details) = hub.inspect(&link).await
        && details.purpose == LinkPurpose::Claim
    {
        return Start::SetUp(hub, link, details);
    }
    if let Some(last) = last {
        return try_again(Again::Hub(last.hub)).await;
    }
    // Perhaps the hub runs on this very computer.
    match tokio::time::timeout(Duration::from_millis(1500), Hub::find("localhost")).await {
        Ok(Ok(hub)) if hub.info().claimed => Start::SignIn(hub),
        _ => Start::Find,
    }
}

pub async fn try_again(again: Again) -> Start {
    match &again {
        Again::Session(saved) => {
            let session = match Session::restore(saved.clone()).await {
                Ok(session) => session,
                Err(error) => return Start::Unreachable(again, error),
            };
            match session.me().await {
                Ok(me) => Start::Inside(session, me),
                Err(error) if error.is_signed_out() => Start::SignedOut(session.hub().clone()),
                Err(error) => Start::Unreachable(again, error),
            }
        }
        Again::Hub(known) => match Hub::find_again(known).await {
            Ok(hub) => Start::SignIn(hub),
            Err(error) => Start::Unreachable(again, error),
        },
    }
}
