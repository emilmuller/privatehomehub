//! A WebSocket as a stream of bytes.

use std::{io, time::Duration};

use bytes::{Bytes, BytesMut};
use hub_tasks::{spawn, timeout};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, duplex, split};

/// Bytes in both directions. The WebSocket is closed when this is dropped.
pub type Socket = DuplexStream;

/// How much goes into one message, and waits on either side of it.
const PIECE: usize = 64 * 1024;

/// Whoever has nothing to say sends an empty message this often. That also keeps everything on the way from closing the
/// connection.
const STILL_HERE: Duration = Duration::from_secs(10);
/// After this much silence, the other end is gone.
const SILENCE: Duration = Duration::from_secs(30);

/// The half of a WebSocket that sends.
pub(crate) trait Says: Send + 'static {
    /// Returns when there is room for more.
    fn say(&mut self, message: Bytes) -> impl Future<Output = io::Result<()>> + Send;
    fn goodbye(self) -> impl Future<Output = ()> + Send;
}

/// The half that receives.
pub(crate) trait Hears: Send + 'static {
    /// Nothing when it is closed.
    fn hear(&mut self) -> impl Future<Output = Option<Bytes>> + Send;
}

pub(crate) fn socket(mut says: impl Says, mut hears: impl Hears) -> Socket {
    let (ours, theirs) = duplex(PIECE);
    let (mut from_us, mut to_us) = split(theirs);
    spawn(async move {
        let sends = async {
            let mut waiting = BytesMut::with_capacity(PIECE);
            loop {
                waiting.reserve(PIECE);
                let message = match timeout(STILL_HERE, from_us.read_buf(&mut waiting)).await {
                    Ok(Ok(0) | Err(_)) => return,
                    Ok(Ok(_)) => waiting.split().freeze(),
                    Err(_) => Bytes::new(),
                };
                if says.say(message).await.is_err() {
                    return;
                }
            }
        };
        let receives = async {
            while let Ok(Some(message)) = timeout(SILENCE, hears.hear()).await {
                if to_us.write_all(&message).await.is_err() {
                    return;
                }
            }
        };
        tokio::select! {
            () = sends => {}
            () = receives => {}
        }
        says.goodbye().await;
    });
    ours
}
