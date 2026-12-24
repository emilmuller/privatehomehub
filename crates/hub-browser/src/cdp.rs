//! Talks to a browser over the Chrome DevTools Protocol.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_tungstenite::tungstenite::{Message, protocol::WebSocketConfig};

use crate::{BrowserError, Result};

/// Pages that take longer than this to answer are stuck.
const LONGEST: Duration = Duration::from_secs(45);

type Waiting = Arc<Mutex<HashMap<u64, oneshot::Sender<std::result::Result<Value, String>>>>>;

/// The last [`Event`] of all.
pub const GONE: &str = "gone";

/// Something the browser says on its own.
#[derive(Debug, Clone)]
pub struct Event {
    pub session: Option<String>,
    pub method: String,
    pub params: Value,
}

/// Cheap to clone. Everything fails once the browser is gone.
#[derive(Clone)]
pub struct Connection {
    out: mpsc::UnboundedSender<Message>,
    waiting: Waiting,
    next: Arc<AtomicU64>,
    events: broadcast::Sender<Event>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Connection {
    pub async fn open(address: &str) -> Result<Self> {
        // Pages can be long, and the only one who talks here is our own browser.
        let config = WebSocketConfig::default().max_message_size(None).max_frame_size(None);
        let (stream, _) = tokio_tungstenite::connect_async_with_config(address, Some(config), true)
            .await
            .map_err(|error| BrowserError::Start(error.to_string()))?;
        let (mut sink, mut stream) = stream.split();
        let (out, mut outgoing) = mpsc::unbounded_channel::<Message>();
        let waiting = Waiting::default();
        let events = broadcast::channel(1024).0;
        tokio::spawn(async move {
            while let Some(message) = outgoing.recv().await {
                if sink.send(message).await.is_err() {
                    return;
                }
            }
        });
        let (answers, news) = (waiting.clone(), events.clone());
        tokio::spawn(async move {
            while let Some(Ok(message)) = stream.next().await {
                let Message::Text(text) = message else { continue };
                let Ok(mut message) = serde_json::from_str::<Value>(&text) else { continue };
                if let Some(id) = message["id"].as_u64() {
                    if let Some(answer) = lock(&answers).remove(&id) {
                        let problem = message["error"]["message"].as_str().map(str::to_owned);
                        let _ = answer.send(problem.map_or_else(|| Ok(message["result"].take()), Err));
                    }
                } else if let Some(method) = message["method"].as_str() {
                    let _ = news.send(Event {
                        session: message["sessionId"].as_str().map(str::to_owned),
                        method: method.to_owned(),
                        params: message["params"].take(),
                    });
                }
            }
            // Whoever still waits hears that the browser is gone.
            lock(&answers).clear();
            let _ = news.send(Event { session: None, method: GONE.into(), params: Value::Null });
        });
        Ok(Self { out, waiting, next: Arc::default(), events })
    }

    pub fn events(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    /// The same as [`Self::call`] for what nobody has to wait for.
    pub fn tell(&self, session: Option<&str>, method: &str, params: Value) {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let mut message = json!({ "id": id, "method": method, "params": params });
        if let Some(session) = session {
            message["sessionId"] = session.into();
        }
        let _ = self.out.send(Message::text(message.to_string()));
    }

    /// `session` is the page it is for, or nothing for the browser as a whole.
    pub async fn call(&self, session: Option<&str>, method: &str, params: Value) -> Result<Value> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let mut message = json!({ "id": id, "method": method, "params": params });
        if let Some(session) = session {
            message["sessionId"] = session.into();
        }
        let (send, answer) = oneshot::channel();
        lock(&self.waiting).insert(id, send);
        self.out.send(Message::text(message.to_string())).map_err(|_| BrowserError::Gone)?;
        let answer = tokio::time::timeout(LONGEST, answer).await;
        lock(&self.waiting).remove(&id);
        match answer {
            Ok(Ok(Ok(result))) => Ok(result),
            Ok(Ok(Err(problem))) => Err(BrowserError::Protocol(problem)),
            Ok(Err(_)) => Err(BrowserError::Gone),
            Err(_) => Err(BrowserError::Page("The page does not answer".into())),
        }
    }
}
