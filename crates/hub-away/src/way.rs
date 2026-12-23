use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex, PoisonError},
};

use hub_protocol::Place;
use iroh::{
    Endpoint,
    endpoint::{Connection, ConnectionError, VarInt},
};
use tokio::{
    io::copy_bidirectional_with_sizes,
    net::{TcpListener, TcpStream},
    sync::Notify,
    task::JoinHandle,
};

use crate::{AwayError, GOODBYE, NOT_KNOWN, PATIENCE, PROTOCOL, Reach, Result, Stream, transport};

const PIECE: usize = 64 * 1024;

/// The device's end: an address on this device that leads to the hub.
///
/// Other programs on the device can use the address as well. All they find there is the hub's own door, as they would
/// at home, and it asks them who they are.
pub struct Way {
    address: SocketAddr,
    line: Arc<Line>,
    work: JoinHandle<()>,
}

/// The connection to the hub, made anew whenever it is gone.
struct Line {
    endpoint: Endpoint,
    place: Mutex<Place>,
    /// Rings when the hub is somewhere else.
    moved: Notify,
    connection: tokio::sync::Mutex<Option<Connection>>,
}

impl Way {
    /// Goes to the hub. `secret` is the one of this device, whose [name](crate::name_of) the hub has to know.
    pub async fn open(secret: &[u8; 32], place: Place) -> Result<Self> {
        let endpoint =
            hub_reach::bind(secret, &Reach::to(&place), PROTOCOL, transport()).await.map_err(AwayError::setup)?;
        let line = Arc::new(Line {
            endpoint,
            place: Mutex::new(place),
            moved: Notify::new(),
            connection: tokio::sync::Mutex::default(),
        });
        line.connection().await?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.map_err(AwayError::setup)?;
        let address = listener.local_addr().map_err(AwayError::setup)?;
        let work = tokio::spawn(pass_on(listener, line.clone()));
        Ok(Self { address, line, work })
    }

    /// Where to call instead of the hub.
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// The hub can be found here from now on.
    pub fn leads_to(&self, place: Place) {
        let is_news = {
            let mut known = self.line.place.lock().unwrap_or_else(PoisonError::into_inner);
            std::mem::replace(&mut *known, place.clone()) != place
        };
        if is_news {
            self.line.moved.notify_waiters();
        }
    }

    /// Makes sure that the hub is still at the other end.
    pub async fn check(&self) -> Result<()> {
        self.line.connection().await.map(drop)
    }
}

impl Drop for Way {
    /// What is on its way still arrives.
    fn drop(&mut self) {
        self.work.abort();
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        let endpoint = self.endpoint.clone();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move { endpoint.close().await });
        }
    }
}

fn is_not_known(why: &ConnectionError) -> bool {
    matches!(why, ConnectionError::ApplicationClosed(why) if why.error_code == VarInt::from_u32(NOT_KNOWN))
}

async fn pass_on(listener: TcpListener, line: Arc<Line>) {
    while let Ok((caller, _)) = listener.accept().await {
        let line = line.clone();
        tokio::spawn(async move {
            if let Err(error) = line.carry(caller).await {
                tracing::debug!(%error, "something did not get to the hub");
            }
        });
    }
}

impl Line {
    async fn connection(&self) -> Result<Connection> {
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
            let connecting = tokio::time::timeout(PATIENCE, self.endpoint.connect(address, PROTOCOL));
            tokio::select! {
                connection = connecting => {
                    let Ok(Ok(connection)) = connection else { return Err(AwayError::Unreachable) };
                    *kept = Some(connection.clone());
                    return Ok(connection);
                }
                // Nobody will answer at the old place.
                () = moved => {}
            }
        }
    }

    async fn stream(&self) -> Result<(Connection, Stream)> {
        let connection = self.connection().await?;
        let (send, receive) = connection.open_bi().await.map_err(|why| match is_not_known(&why) {
            true => AwayError::TurnedAway,
            false => AwayError::Unreachable,
        })?;
        Ok((connection, tokio::io::join(receive, send)))
    }

    async fn carry(&self, mut caller: TcpStream) -> Result<()> {
        _ = caller.set_nodelay(true);
        let (connection, mut stream) = self.stream().await?;
        let carried = copy_bidirectional_with_sizes(&mut caller, &mut stream, PIECE, PIECE).await;
        // Somebody gave up without having heard a word. Then the hub is not at the other end any more, such as after
        // this device slept, and the next one should not have to find that out as well.
        if matches!(carried, Ok((1.., 0))) {
            connection.close(VarInt::from_u32(GOODBYE), b"nobody there");
        }
        Ok(())
    }
}
