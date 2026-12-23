use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use futures::future::BoxFuture;
use hub_protocol::Place;
use hub_reach::{Flows, FlowsWith};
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
    /// Packets that may get lost, to this device and back. The device opens the same number, see [`crate::Way::flow`].
    pub flows: FlowsWith,
}

/// The hub's end. It is closed when this is dropped.
pub struct Door {
    endpoint: Endpoint,
    reach: Reach,
    moved: Arc<Notify>,
}

/// Everybody who is here now.
#[derive(Clone, Default)]
struct Guests {
    lines: Arc<Mutex<HashMap<DeviceName, Vec<Connection>>>>,
    flows: Flows,
}

impl Guests {
    fn lines(&self) -> std::sync::MutexGuard<'_, HashMap<DeviceName, Vec<Connection>>> {
        self.lines.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn flows_with(&self, device: DeviceName) -> FlowsWith {
        let guests = self.clone();
        // The newest one, because an older one may be dead without knowing it.
        self.flows.with(device, move || {
            guests.lines().get(&device)?.iter().rev().find(|line| line.close_reason().is_none()).cloned()
        })
    }

    fn leaves(&self, device: DeviceName, connection: &Connection) {
        let mut lines = self.lines();
        if let Some(its) = lines.get_mut(&device) {
            its.retain(|other| other.stable_id() != connection.stable_id());
            if its.is_empty() {
                lines.remove(&device);
            }
        }
    }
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
    let guests = Guests::default();
    let knocking = Arc::new(Semaphore::new(KNOCKING));
    while let Some(incoming) = endpoint.accept().await {
        match knocking.clone().try_acquire_owned() {
            Ok(knocks) => {
                tokio::spawn(receive(incoming, knocks, porter.clone(), visits.clone(), guests.clone()));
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
    guests: Guests,
) {
    let Ok(Ok(connection)) = tokio::time::timeout(PATIENCE, incoming).await else { return };
    let device = *connection.remote_id().as_bytes();
    if !porter.knows(device).await {
        return turn_away(&connection);
    }
    drop(knocks);
    guests.lines().entry(device).or_default().push(connection.clone());
    // Packets only go where somebody opened a flow for this device, and that ends with its connection too.
    tokio::join!(serve(device, &connection, &*porter, &visits, &guests), guests.flows.follow(device, &connection));
    guests.leaves(device, &connection);
}

async fn serve(
    device: DeviceName,
    connection: &Connection,
    porter: &dyn Porter,
    visits: &mpsc::Sender<Visit>,
    guests: &Guests,
) {
    while let Ok((send, receive)) = connection.accept_bi().await {
        if !porter.knows(device).await {
            return turn_away(connection);
        }
        if visits
            .send(Visit { device, stream: tokio::io::join(receive, send), flows: guests.flows_with(device) })
            .await
            .is_err()
        {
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
