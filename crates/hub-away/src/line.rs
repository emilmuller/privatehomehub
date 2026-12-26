use std::sync::{Mutex, PoisonError};

use hub_protocol::Place;
use hub_reach::{Flow, Flows};
use iroh::{
    Endpoint,
    endpoint::{Connection, ConnectionError, VarInt},
};
use n0_future::{task, time::timeout};
use tokio::sync::Notify;

use crate::{AwayError, GOODBYE, NOT_KNOWN, PATIENCE, Reach, Result, Stream, close, transport};

/// There is only one other end here, wherever it is.
const HUB: [u8; 32] = [0; 32];

/// The connection to the hub, made anew whenever it is gone.
pub struct Line {
    endpoint: Endpoint,
    protocol: &'static [u8],
    place: Mutex<Place>,
    /// Rings when the hub is somewhere else.
    moved: Notify,
    connection: tokio::sync::Mutex<Option<Connection>>,
    flows: Flows,
}

impl Drop for Line {
    fn drop(&mut self) {
        close(&self.endpoint);
    }
}

impl Line {
    pub async fn open(secret: &[u8; 32], place: Place, protocol: &'static [u8]) -> Result<Self> {
        let endpoint =
            hub_reach::bind(secret, &Reach::to(&place), protocol, transport()).await.map_err(AwayError::setup)?;
        let line = Self {
            endpoint,
            protocol,
            place: Mutex::new(place),
            moved: Notify::new(),
            connection: tokio::sync::Mutex::default(),
            flows: Flows::default(),
        };
        line.connection().await?;
        Ok(line)
    }

    pub fn leads_to(&self, place: Place) {
        let is_news = {
            let mut known = self.place.lock().unwrap_or_else(PoisonError::into_inner);
            std::mem::replace(&mut *known, place.clone()) != place
        };
        if is_news {
            self.moved.notify_waiters();
        }
    }

    /// `connection` says where packets go at the moment.
    pub fn flow(&self, number: u64, connection: impl Fn() -> Option<Connection> + Send + Sync + 'static) -> Flow {
        self.flows.with(HUB, connection).open(number)
    }

    /// The connection, unless it is being made anew.
    pub fn now(&self) -> Option<Connection> {
        let kept = self.connection.try_lock().ok()?;
        kept.clone().filter(|connection| connection.close_reason().is_none())
    }

    pub async fn connection(&self) -> Result<Connection> {
        let mut kept = self.connection.lock().await;
        match kept.as_ref().map(|connection| (connection, connection.close_reason())) {
            Some((connection, None)) => return Ok(connection.clone()),
            // It may be known again the next time.
            Some((_, Some(why))) if is_not_known(&why) => {
                *kept = None;
                return Err(AwayError::TurnedAway);
            }
            _ => {}
        }
        loop {
            let moved = self.moved.notified();
            let place = self.place.lock().unwrap_or_else(PoisonError::into_inner).clone();
            let address = hub_reach::address(&place).ok_or(AwayError::Unreachable)?;
            let connecting = timeout(PATIENCE, self.endpoint.connect(address, self.protocol));
            tokio::select! {
                connection = connecting => {
                    let Ok(Ok(connection)) = connection else { return Err(AwayError::Unreachable) };
                    *kept = Some(connection.clone());
                    let (flows, followed) = (self.flows.clone(), connection.clone());
                    task::spawn(async move { flows.follow(HUB, &followed).await });
                    return Ok(connection);
                }
                // Nobody will answer at the old place.
                () = moved => {}
            }
        }
    }

    /// Bytes to the hub and back. The connection is there to be closed if nobody answers.
    pub async fn stream(&self) -> Result<(Connection, Stream)> {
        let connection = self.connection().await?;
        let (send, receive) = connection.open_bi().await.map_err(|why| match is_not_known(&why) {
            true => AwayError::TurnedAway,
            false => AwayError::Unreachable,
        })?;
        Ok((connection, tokio::io::join(receive, send)))
    }
}

/// Nobody is at the other end any more, so the next one makes a new connection.
pub fn hang_up(connection: &Connection) {
    connection.close(VarInt::from_u32(GOODBYE), b"nobody there");
}

fn is_not_known(why: &ConnectionError) -> bool {
    matches!(why, ConnectionError::ApplicationClosed(why) if why.error_code == VarInt::from_u32(NOT_KNOWN))
}
