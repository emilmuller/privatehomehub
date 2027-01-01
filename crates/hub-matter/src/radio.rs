//! Talks with a new device over Bluetooth.
//!
//! The messages of Matter are longer than what goes over Bluetooth at once, so they are cut into pieces that both sides
//! confirm. Whoever has the Bluetooth only carries these pieces, and can be somewhere else, such as an app on a phone.

use std::rc::Rc;

use rs_matter::{
    error::{Error, ErrorCode},
    transport::network::btp::Btp,
};
use tokio::sync::{Mutex, MutexGuard, mpsc};

use crate::{Packets, adding::PEER};

/// The longest piece there is.
const LONGEST: usize = 512;

pub(crate) struct Radio {
    pub pieces: Rc<Btp>,
    /// Messages for the device. The way there takes them one by one, and nobody else has to wait for that.
    messages: Mutex<mpsc::UnboundedReceiver<Vec<u8>>>,
}

/// One connection. There can't be another one before it has ended.
pub(crate) struct Connection<'a> {
    pieces: &'a Btp,
    messages: MutexGuard<'a, mpsc::UnboundedReceiver<Vec<u8>>>,
}

impl Radio {
    /// Messages to a device go into the other end.
    pub fn new() -> (Self, mpsc::UnboundedSender<Vec<u8>>) {
        let (says, messages) = mpsc::unbounded_channel();
        (Self { pieces: Rc::new(Btp::new()), messages: Mutex::new(messages) }, says)
    }

    /// Only one at a time. A device waits for the other one to begin, and `begins` is false there.
    pub async fn begin(&self, begins: bool) -> Connection<'_> {
        let mut messages = self.messages.lock().await;
        while messages.try_recv().is_ok() {}
        self.pieces.reset();
        self.pieces.set_initiator(begins);
        Connection { pieces: &self.pieces, messages }
    }
}

impl Connection<'_> {
    /// Until the connection is lost.
    pub async fn carry(&mut self, packets: Packets) -> Result<(), Error> {
        let Packets { most, to_device, mut from_device } = packets;
        let pieces = self.pieces;
        let says = async {
            let mut piece = [0; LONGEST];
            loop {
                match pieces.process_outgoing(most, &mut piece)? {
                    0 => pieces.wait_outgoing().await,
                    length => {
                        to_device.send(piece[..length].to_vec()).await.map_err(|_| ErrorCode::NoNetworkInterface)?
                    }
                }
            }
        };
        let hears = async {
            while let Some(piece) = from_device.recv().await {
                if !piece.is_empty() {
                    pieces.process_incoming(most, PEER, &piece)?;
                }
            }
            Ok(())
        };
        let cuts = async {
            while let Some(message) = self.messages.recv().await {
                // One that isn't taken is said again by whoever it is from, or not needed any more.
                if let Err(error) = pieces.send(&message, PEER).await {
                    tracing::debug!(%error, "A message over Bluetooth is lost");
                }
            }
            Ok(())
        };
        tokio::select! {
            ended = says => ended,
            ended = hears => ended,
            ended = cuts => ended,
        }
    }
}

impl Drop for Connection<'_> {
    fn drop(&mut self) {
        self.pieces.reset();
    }
}
