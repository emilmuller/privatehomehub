//! What stands in for a browser in tests.

use std::io;

use bytes::Bytes;
use futures::{
    FutureExt, SinkExt, StreamExt,
    future::BoxFuture,
    stream::{SplitSink, SplitStream},
};
use tokio::net::TcpStream;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};

use crate::{
    Open, PATH, Socket,
    socket::{Hears, Says, socket},
};

type Connection = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Opens WebSockets to an address without encryption, such as `127.0.0.1:7480`.
pub struct Elsewhere(pub String);

impl Open for Elsewhere {
    fn open(&self) -> BoxFuture<'_, io::Result<Socket>> {
        async {
            let (connection, _) =
                connect_async(format!("ws://{}{PATH}", self.0)).await.map_err(io::Error::other)?;
            let (says, hears) = connection.split();
            Ok(socket(ToHub(says), FromHub(hears)))
        }
        .boxed()
    }
}

struct ToHub(SplitSink<Connection, Message>);

impl Says for ToHub {
    async fn say(&mut self, message: Bytes) -> io::Result<()> {
        self.0.send(Message::Binary(message)).await.map_err(io::Error::other)
    }

    async fn goodbye(mut self) {
        _ = self.0.close().await;
    }
}

struct FromHub(SplitStream<Connection>);

impl Hears for FromHub {
    async fn hear(&mut self) -> Option<Bytes> {
        loop {
            match self.0.next().await?.ok()? {
                Message::Binary(message) => return Some(message),
                Message::Close(_) => return None,
                _ => {}
            }
        }
    }
}
