//! Talks to a browser over the Chrome DevTools Protocol.
//!
//! It goes through a pipe that only the hub and the browser hold. Whoever could join in would be signed in wherever the
//! browser is, so there is no port that other programs on this computer could try.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
    sync::{broadcast, mpsc, oneshot},
};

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
    out: mpsc::UnboundedSender<Vec<u8>>,
    waiting: Waiting,
    next: Arc<AtomicU64>,
    events: broadcast::Sender<Event>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Connection {
    /// `to` and `from` are the ends of the pipe to the browser. Each message ends with a zero.
    pub fn open(
        mut to: impl AsyncWrite + Send + Unpin + 'static,
        from: impl AsyncRead + Send + Unpin + 'static,
    ) -> Self {
        let (out, mut outgoing) = mpsc::unbounded_channel::<Vec<u8>>();
        let waiting = Waiting::default();
        let events = broadcast::channel(1024).0;
        tokio::spawn(async move {
            while let Some(mut message) = outgoing.recv().await {
                message.push(0);
                if to.write_all(&message).await.is_err() || to.flush().await.is_err() {
                    return;
                }
            }
        });
        let (answers, news) = (waiting.clone(), events.clone());
        tokio::spawn(async move {
            let mut from = BufReader::with_capacity(256 * 1024, from);
            let mut text = Vec::new();
            loop {
                text.clear();
                if !matches!(from.read_until(0, &mut text).await, Ok(1..)) {
                    break;
                }
                if text.last() == Some(&0) {
                    text.pop();
                }
                let Ok(mut message) = serde_json::from_slice::<Value>(&text) else { continue };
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
        Self { out, waiting, next: Arc::default(), events }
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
        let _ = self.out.send(message.to_string().into_bytes());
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
        self.out.send(message.to_string().into_bytes()).map_err(|_| BrowserError::Gone)?;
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
