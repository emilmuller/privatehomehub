//! Where the browsers of guests connect. Each has one WebSocket, and shows with a key that it is the one from before.

use std::{net::SocketAddr, sync::Arc, time::Duration};

use axum::{
    extract::{
        ConnectInfo, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use hub_web::visitors::{Visit, place};
use tokio::{sync::watch, time::timeout};

use crate::{Guests, Inner};

/// A browser that has got the question answers at once.
const PATIENCE: Duration = Duration::from_secs(20);
/// A page says something more often than this, unless its computer is asleep.
const SILENCE: Duration = Duration::from_secs(60);
/// What a guest says is a name, a key and how to connect.
const LARGEST: usize = 64 * 1024;
const QUESTION: &[u8] = b"private home hub, a guest, version 2";

/// What a browser hears next. Only the newest counts, because it always is everything there is to say.
pub type Says = watch::Sender<Option<Vec<u8>>>;

pub async fn come(
    State(guests): State<Guests>,
    ConnectInfo(from): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    let Some(visit) = guests.0.visitors.enter(place(from, &headers)) else {
        return (StatusCode::TOO_MANY_REQUESTS, "Too many people are trying to join. Try again later.").into_response();
    };
    // Whoever has the page open does not keep the hub running.
    let inner = Arc::downgrade(&guests.0);
    upgrade.max_message_size(LARGEST).max_frame_size(LARGEST).on_upgrade(async move |mut socket| {
        let Some(browser) = ask(&mut socket).await else { return };
        let (says, heard) = watch::channel(None);
        let Some(inner) = inner.upgrade() else { return };
        // The same page can have come back before the hub noticed that it had gone. The older connection ends with this,
        // because nobody is left who could tell it something.
        let mine = heard.clone();
        inner.doors.lock().insert(browser, says);
        let weak = Arc::downgrade(&inner);
        drop(inner);
        let arrived = |packet: &[u8]| {
            let Some(inner) = weak.upgrade() else { return false };
            Inner::arrived(&inner, browser, packet);
            true
        };
        serve(socket, heard, arrived, visit).await;
        if let Some(inner) = weak.upgrade() {
            let mut doors = inner.doors.lock();
            if doors.get(&browser).is_some_and(|now| now.subscribe().same_channel(&mine)) {
                doors.remove(&browser);
            }
        }
    })
}

/// Finds out by which key to know a browser. Nobody can take that of another one.
async fn ask(socket: &mut WebSocket) -> Option<[u8; 32]> {
    let mut question = [0; 32];
    hub_primitives::random(&mut question);
    socket.send(Message::Binary(question.to_vec().into())).await.ok()?;
    let answer = loop {
        match timeout(PATIENCE, socket.recv()).await.ok()??.ok()? {
            Message::Binary(answer) => break answer,
            Message::Close(_) => return None,
            _ => {}
        }
    };
    let (browser, signature) = answer.split_first_chunk::<32>()?;
    hub_primitives::ed25519_verify(browser, &[QUESTION, &question].concat(), signature).ok()?;
    Some(*browser)
}

async fn serve(
    mut socket: WebSocket,
    mut heard: watch::Receiver<Option<Vec<u8>>>,
    arrived: impl Fn(&[u8]) -> bool,
    _visit: Visit,
) {
    loop {
        tokio::select! {
            says = heard.changed() => {
                let packet = heard.borrow_and_update().clone();
                let (Ok(()), Some(packet)) = (says, packet) else { return };
                if !matches!(timeout(PATIENCE, socket.send(Message::Binary(packet.into()))).await, Ok(Ok(()))) {
                    return;
                }
            }
            came = timeout(SILENCE, socket.recv()) => match came {
                Ok(Some(Ok(Message::Binary(packet)))) => {
                    if !arrived(&packet) {
                        return;
                    }
                }
                Ok(Some(Ok(Message::Close(_)) | Err(_)) | None) | Err(_) => return,
                Ok(Some(Ok(_))) => {}
            },
        }
    }
}
