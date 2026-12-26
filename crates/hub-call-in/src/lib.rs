//! Takes a device into the calls of its hub, wherever the device is.
//!
//! [`Phone`] puts together what an app needs: its chats, its connection to the hub, and the engine for calls. It draws
//! nothing. [`Guests`] is about people who join with a link.
//!
//! At home it talks to the hub directly. Anywhere else only the way of `hub-away` leads there, which looks like nothing
//! that a call knows. So this does on the device what a hub does for a call in another home: it stands in for the hub,
//! and passes packets on as they are.

mod guests;
mod phone;

use std::{sync::Arc, time::Duration};

pub use guests::{Guests, Waiting, link_of};
use hub_client::{
    Error, Flow, Session,
    protocol::chats::{JoinCall, JoinedCall},
};
use hub_relay::{Passing, RelayError};
pub use phone::{Phone, others};
use tokio::time::timeout;
use uuid::Uuid;

/// The hub says something every few seconds. After this long without anything, the call is over.
const SILENCE: Duration = Duration::from_secs(30);

fn unreadable(error: RelayError) -> Error {
    tracing::warn!(%error, "the hub and this device do not understand each other in a call");
    Error::Protocol
}

/// Goes into the call of a chat, or begins one.
pub async fn join(session: &Session, chat: Uuid, join: JoinCall) -> Result<JoinedCall, Error> {
    let number = Uuid::new_v4().as_u64_pair().0;
    let Some(flow) = session.hub().flow(number) else { return session.join_call(chat, &join).await };
    let sender = flow.sender();
    let passing = Passing::open(None, Arc::new(move |packet: &[u8]| _ = sender.send(packet)));
    let device = join.terms;
    let hidden = Passing::hide(&device).map_err(unreadable)?;
    let mut joined = session.join_call(chat, &JoinCall { terms: hidden, flow: Some(number), ..join }).await?;
    joined.terms = passing.agree(&device, joined.terms).map_err(unreadable)?;
    tokio::spawn(pass_on(flow, passing));
    Ok(joined)
}

async fn pass_on(mut flow: Flow, passing: Passing) {
    while let Ok(Some(packet)) = timeout(SILENCE, flow.receive()).await {
        passing.arrived(&packet);
    }
}
