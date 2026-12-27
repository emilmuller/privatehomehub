//! The end of the hub.

use std::{io, time::Duration};

use axum::extract::ws::{Message, WebSocket};
use bytes::Bytes;
use futures::{
    SinkExt, StreamExt,
    stream::{SplitSink, SplitStream},
};
use tokio_rustls::TlsAcceptor;
use yamux::Mode;

use crate::{
    Many, Result, WayError, Who,
    greeting::{hear_greeting, question},
    socket::{Hears, Says, socket},
};

/// Whoever opens a WebSocket has to say who they are within this time.
const PATIENCE: Duration = Duration::from_secs(20);

/// How much one page may do at the same time.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub streams: usize,
    /// How many bytes may be on their way before the hub has read them. At least 256 KB for each stream.
    pub room: usize,
}

/// Lets in whoever is at the other end of a WebSocket, if `may_come` agrees. It also says how much they may do.
pub async fn receive(
    web_socket: WebSocket,
    tls: &TlsAcceptor,
    limits: impl FnOnce(Who) -> Limits,
    may_come: impl AsyncFnOnce(Who) -> bool,
) -> Result<(Who, Many)> {
    let (says, hears) = web_socket.split();
    let socket = socket(ToPage(says), FromPage(hears));
    let greeting = async {
        let mut stream = tls.accept(socket).await?;
        let question = question(stream.get_ref().1)?;
        let who = hear_greeting(&mut stream, &question, may_come).await?;
        Ok::<_, WayError>((who, stream))
    };
    let (who, stream) =
        tokio::time::timeout(PATIENCE, greeting).await.map_err(|_| io::Error::from(io::ErrorKind::TimedOut))??;
    let Limits { streams, room } = limits(who);
    Ok((who, Many::over(stream, Mode::Server, streams, room)))
}

struct ToPage(SplitSink<WebSocket, Message>);

impl Says for ToPage {
    async fn say(&mut self, message: Bytes) -> io::Result<()> {
        self.0.send(Message::Binary(message)).await.map_err(io::Error::other)
    }

    async fn goodbye(mut self) {
        _ = tokio::time::timeout(Duration::from_secs(2), self.0.close()).await;
    }
}

struct FromPage(SplitStream<WebSocket>);

impl Hears for FromPage {
    async fn hear(&mut self) -> Option<Bytes> {
        loop {
            match self.0.next().await?.ok()? {
                Message::Binary(message) => return Some(message),
                Message::Close(_) => return None,
                Message::Text(_) | Message::Ping(_) | Message::Pong(_) => {}
            }
        }
    }
}
