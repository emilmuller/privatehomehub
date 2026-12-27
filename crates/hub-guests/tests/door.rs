//! Guests who open a link, as far as the hub sees them. Here their browsers are programs.

use std::{net::SocketAddr, time::Duration};

use futures::{SinkExt, StreamExt};
use hub_guests::{Guests, Link, Setup, Works};
use hub_meet::{
    Keys,
    link::new_secret,
    talk::{Stage, ToGuest, ToHub, read_packet},
};
use hub_primitives::{ed25519_public, ed25519_sign};
use hub_relay::Calls;
use tokio::{net::TcpListener, sync::mpsc::unbounded_channel, time::timeout};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};
use uuid::Uuid;

type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

struct Hub {
    guests: Guests,
    address: SocketAddr,
    keys: Keys,
}

async fn hub() -> Hub {
    let calls = Calls::start(unbounded_channel().0, None).unwrap();
    let guests = Guests::start(Setup { servers: vec![], calls, changed: unbounded_channel().0 });
    let keys = Keys::of(&new_secret());
    let works = Works::Until(i64::MAX);
    let link = Link { id: keys.id, chat: Uuid::new_v4(), key: keys.door.clone(), card: vec![1].into(), works };
    guests.keep(vec![link]);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = guests.router().into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, router).await });
    Hub { guests, address, keys }
}

async fn next(socket: &mut Socket) -> Option<Vec<u8>> {
    loop {
        match timeout(Duration::from_secs(5), socket.next()).await.expect("the hub says something")?.ok()? {
            Message::Binary(data) => return Some(data.into()),
            Message::Close(_) => return None,
            _ => {}
        }
    }
}

impl Hub {
    /// Connects as the browser with this key.
    async fn knock(&self, seed: [u8; 32], signs: [u8; 32]) -> Socket {
        let (mut socket, _) = connect_async(format!("ws://{}/meet/way", self.address)).await.unwrap();
        let question = next(&mut socket).await.unwrap();
        let signed = ed25519_sign(&signs, &[b"private home hub, a guest, version 2", &question[..]].concat());
        socket.send(Message::binary([&ed25519_public(&seed)[..], &signed].concat())).await.unwrap();
        socket
    }
}

async fn say(socket: &mut Socket, keys: &Keys, seed: [u8; 32], number: u32) {
    let said = ToHub { number, ..ToHub::default() };
    let packet = said.seal(keys.id, &keys.door, &ed25519_public(&seed));
    // Somebody whose connection was closed notices that when they listen.
    _ = socket.send(Message::binary(packet)).await;
}

async fn hears(socket: &mut Socket, keys: &Keys, seed: [u8; 32]) -> ToGuest {
    let packet = next(socket).await.unwrap();
    let (_, sealed) = read_packet(&packet).unwrap();
    ToGuest::open(&keys.door, &ed25519_public(&seed), sealed).unwrap()
}

#[tokio::test]
async fn a_guest_gets_to_the_hub_and_nobody_takes_their_place() {
    let hub = hub().await;
    let (maria, other) = ([1; 32], [2; 32]);
    let mut socket = hub.knock(maria, maria).await;
    say(&mut socket, &hub.keys, maria, 1).await;
    let heard = hears(&mut socket, &hub.keys, maria).await;
    assert_eq!((heard.stage, heard.heard), (Stage::Open, 1));
    assert_eq!(heard.card.unwrap().0, [1]);
    assert_eq!(hub.guests.chats().len(), 1);

    // Another browser with the same link says that it is hers.
    let mut thief = hub.knock(maria, other).await;
    say(&mut thief, &hub.keys, maria, 2).await;
    assert_eq!(next(&mut thief).await, None);

    // She loads the page again, and the hub goes on where they were.
    let mut again = hub.knock(maria, maria).await;
    say(&mut again, &hub.keys, maria, 2).await;
    assert_eq!(hears(&mut again, &hub.keys, maria).await.heard, 2);
    assert_eq!(next(&mut socket).await, None, "the older connection ends");
}

#[tokio::test]
async fn somebody_with_an_old_link_hears_that_it_is_gone() {
    let hub = hub().await;
    let mut socket = hub.knock([1; 32], [1; 32]).await;
    say(&mut socket, &Keys::of(&new_secret()), [1; 32], 1).await;
    assert_eq!(next(&mut socket).await.unwrap(), [0]);
    assert!(hub.guests.chats().is_empty());
}
