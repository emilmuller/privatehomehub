use std::{sync::Arc, time::Duration};

use futures::future::BoxFuture;
use hub_protocol::Place;
use iroh::{
    Endpoint, Watcher,
    endpoint::{Connection, Incoming, VarInt},
};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, mpsc};

use crate::{AwayError, DeviceName, GOODBYE, NOT_KNOWN, PATIENCE, PROTOCOL, Reach, Result, Stream, transport};

/// Strangers at the door at the same time. Finding out who they are costs something.
const KNOCKING: usize = 32;

/// How long to wait for the outside world to say how this hub looks from there.
const LOOKING: Duration = Duration::from_secs(6);

/// Decides which devices are let in. Asked for every stream, so whoever is not known any more gets no new one.
pub trait Porter: Send + Sync + 'static {
    fn knows(&self, device: DeviceName) -> BoxFuture<'_, bool>;
}

/// A device that has something to say.
pub struct Visit {
    pub device: DeviceName,
    pub stream: Stream,
}

/// The hub's end. It is closed when this is dropped.
pub struct Door {
    endpoint: Endpoint,
    reach: Reach,
    moved: Arc<Notify>,
}

impl Door {
    /// Whoever comes is in the channel, until the door is closed.
    pub async fn open(
        secret: &[u8; 32],
        reach: Reach,
        porter: Arc<dyn Porter>,
    ) -> Result<(Self, mpsc::Receiver<Visit>)> {
        let endpoint = hub_reach::bind(secret, &reach, PROTOCOL, transport()).await.map_err(AwayError::setup)?;
        let (visits, come) = mpsc::channel(16);
        let moved = Arc::new(Notify::new());
        tokio::spawn(let_in(endpoint.clone(), porter, visits));
        tokio::spawn(notice_moves(endpoint.clone(), moved.clone()));
        Ok((Self { endpoint, reach, moved }, come))
    }

    /// Where devices find this hub now.
    pub fn place(&self) -> Place {
        self.reach.place(&self.endpoint)
    }

    /// The same, but waits a moment until the outside world has said how this hub looks from there.
    pub async fn settled_place(&self) -> Place {
        if matches!(self.reach, Reach::Internet { .. }) {
            _ = tokio::time::timeout(LOOKING, self.endpoint.online()).await;
        }
        self.place()
    }

    /// Rings when the hub can be found somewhere else than before.
    pub fn moved(&self) -> Arc<Notify> {
        self.moved.clone()
    }

    pub async fn close(&self) {
        self.endpoint.close().await;
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        let endpoint = self.endpoint.clone();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move { endpoint.close().await });
        }
    }
}

async fn let_in(endpoint: Endpoint, porter: Arc<dyn Porter>, visits: mpsc::Sender<Visit>) {
    let knocking = Arc::new(Semaphore::new(KNOCKING));
    while let Some(incoming) = endpoint.accept().await {
        match knocking.clone().try_acquire_owned() {
            Ok(knocks) => {
                tokio::spawn(receive(incoming, knocks, porter.clone(), visits.clone()));
            }
            Err(_) => incoming.refuse(),
        }
    }
}

async fn receive(
    incoming: Incoming,
    knocks: OwnedSemaphorePermit,
    porter: Arc<dyn Porter>,
    visits: mpsc::Sender<Visit>,
) {
    let Ok(Ok(connection)) = tokio::time::timeout(PATIENCE, incoming).await else { return };
    let device = *connection.remote_id().as_bytes();
    if !porter.knows(device).await {
        return turn_away(&connection);
    }
    drop(knocks);
    while let Ok((send, receive)) = connection.accept_bi().await {
        if !porter.knows(device).await {
            return turn_away(&connection);
        }
        if visits.send(Visit { device, stream: tokio::io::join(receive, send) }).await.is_err() {
            return connection.close(VarInt::from_u32(GOODBYE), b"goodbye");
        }
    }
}

fn turn_away(connection: &Connection) {
    tracing::debug!("a device that nobody here knows was at the door");
    connection.close(VarInt::from_u32(NOT_KNOWN), b"I do not know you");
}

async fn notice_moves(endpoint: Endpoint, moved: Arc<Notify>) {
    let mut address = endpoint.watch_addr();
    let closed = endpoint.closed();
    tokio::pin!(closed);
    loop {
        tokio::select! {
            Ok(_) = address.updated() => moved.notify_one(),
            _ = &mut closed => return,
            else => return,
        }
    }
}
