//! The end of the page.

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::Duration,
};

use futures::future::BoxFuture;
use hub_crypto::away::AwayKey;
use hub_tasks::{sleep, timeout};
use hub_tls::{Trust, client_config};
use rustls_pki_types::ServerName;
use tokio::sync::Mutex;
use tokio_rustls::TlsConnector;
use yamux::Mode;

use crate::{
    Many, Result, Socket, Stream,
    greeting::{greet, question},
};

/// Long enough for the other side of the world.
const PATIENCE: Duration = Duration::from_secs(20);

/// The first time, somebody waits in front of the page, and one connection that fails says little: the address may be a
/// few minutes old, or the hub has just started again. So there are as many more tries as pauses. Later on, whoever needs
/// something from the hub tries again anyway.
const PAUSES: [Duration; 3] = [Duration::from_millis(500), Duration::from_secs(1), Duration::from_secs(2)];
/// A connection that takes longer may never open, and a new one often does.
const ONE_TRY: Duration = Duration::from_secs(6);

/// What the hub allows, see `Limits`.
const MOST: usize = 128;
/// What the hub may send before the page has read any of it. Large photos come through here.
const ROOM: usize = 64 << 20;

/// Opens a WebSocket to the hub.
pub trait Open: Send + Sync + 'static {
    fn open(&self) -> BoxFuture<'_, io::Result<Socket>>;
}

/// Leads to the hub, and is made anew whenever it is gone.
pub struct Way {
    opens: Box<dyn Open>,
    tls: TlsConnector,
    device: Option<AwayKey>,
    many: Mutex<Option<Many>>,
    has_opened: AtomicBool,
}

impl Way {
    /// `trust` decides who may be at the other end. The hub has to know `device`. Without one, all that can be done there
    /// is to sign in. Nothing is opened before somebody needs it.
    pub fn new(opens: impl Open, trust: Trust, device: Option<AwayKey>) -> io::Result<Self> {
        let mut tls = client_config(trust).map_err(io::Error::other)?;
        tls.alpn_protocols.clear();
        Ok(Self {
            opens: Box::new(opens),
            tls: Arc::new(tls).into(),
            device,
            many: Mutex::default(),
            has_opened: AtomicBool::new(false),
        })
    }

    /// Bytes to the hub and back.
    pub async fn stream(&self) -> Result<Stream> {
        let mut many = self.many.lock().await;
        if let Some(open) = many.as_ref().filter(|many| !many.is_closed())
            && let Ok(stream) = open.open().await
        {
            return Ok(stream);
        }
        *many = None;
        let new = timeout(PATIENCE, self.connect()).await.map_err(|_| io::Error::from(io::ErrorKind::TimedOut))??;
        let stream = new.open().await?;
        *many = Some(new);
        Ok(stream)
    }

    /// Makes sure that there is a hub at the other end.
    pub async fn check(&self) -> Result<()> {
        self.stream().await.map(drop)
    }

    /// Whatever is open now is of no use any more, such as after the network has changed.
    pub async fn hang_up(&self) {
        *self.many.lock().await = None;
    }

    async fn open(&self) -> io::Result<Socket> {
        let mut pauses = PAUSES.into_iter();
        loop {
            let opened = timeout(ONE_TRY, self.opens.open()).await;
            let error = match opened.unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into())) {
                Ok(socket) => {
                    self.has_opened.store(true, Relaxed);
                    return Ok(socket);
                }
                Err(error) => error,
            };
            match pauses.next().filter(|_| !self.has_opened.load(Relaxed)) {
                Some(pause) => sleep(pause).await,
                None => return Err(error),
            }
        }
    }

    async fn connect(&self) -> Result<Many> {
        let socket = self.open().await?;
        // The key says who this is, and nobody reads the name.
        let name = ServerName::try_from("hub").map_err(io::Error::other)?;
        let mut stream = self.tls.connect(name, socket).await?;
        let question = question(stream.get_ref().1)?;
        greet(&mut stream, &question, self.device.as_ref()).await?;
        Ok(Many::over(stream, Mode::Client, MOST, ROOM))
    }
}
