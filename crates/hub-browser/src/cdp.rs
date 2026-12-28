//! Talks to a browser over the Chrome DevTools Protocol.
//!
//! It goes through a pipe that only the hub and the browser hold. Whoever could join in would be signed in wherever the
//! browser is, so there is no port that other programs on this computer could try.

use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
    sync::{broadcast, mpsc, oneshot},
};

use crate::{BrowserError, Result};

/// Pages that take longer than this to answer are stuck.
const LONGEST: Duration = Duration::from_secs(45);

type Waiting = Arc<Mutex<HashMap<u64, Call>>>;

/// Something that the browser has not answered yet.
struct Call {
    session: Option<String>,
    answer: oneshot::Sender<std::result::Result<Value, String>>,
}

/// The last [`Event`] of all.
pub const GONE: &str = "gone";

/// A page or a frame is gone.
const LEFT: &str = "Target.detachedFromTarget";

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
                    if let Some(call) = answers.lock().remove(&id) {
                        let problem = message["error"]["message"].as_str().map(str::to_owned);
                        let _ = call.answer.send(problem.map_or_else(|| Ok(message["result"].take()), Err));
                    }
                } else if let Some(method) = message["method"].as_str() {
                    if method == LEFT {
                        leave(&answers, message["params"]["sessionId"].as_str());
                    }
                    let _ = news.send(Event {
                        session: message["sessionId"].as_str().map(str::to_owned),
                        method: method.to_owned(),
                        params: message["params"].take(),
                    });
                }
            }
            // Whoever still waits hears that the browser is gone.
            answers.lock().clear();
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
        self.waiting.lock().insert(id, Call { session: session.map(str::to_owned), answer: send });
        self.out.send(message.to_string().into_bytes()).map_err(|_| BrowserError::Gone)?;
        let answer = tokio::time::timeout(LONGEST, answer).await;
        self.waiting.lock().remove(&id);
        match answer {
            Ok(Ok(Ok(result))) => Ok(result),
            Ok(Ok(Err(problem))) => Err(BrowserError::Protocol(problem)),
            Ok(Err(_)) => Err(BrowserError::Gone),
            Err(_) => Err(BrowserError::Page("The page does not answer".into())),
        }
    }
}

/// The browser answers nothing any more that a page was still asked when it went away.
fn leave(waiting: &Waiting, session: Option<&str>) {
    let Some(session) = session else { return };
    for (_, call) in waiting.lock().extract_if(|_, call| call.session.as_deref() == Some(session)) {
        let _ = call.answer.send(Err("The page is gone".into()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn nobody_waits_for_a_page_that_is_gone() {
        let (ours, theirs) = tokio::io::duplex(4096);
        let (from, to) = tokio::io::split(ours);
        let connection = Connection::open(to, from);
        let (mut asked, mut says) = tokio::io::split(theirs);
        let browser = async {
            // Both questions are there before the page goes.
            let mut heard = BufReader::new(&mut asked);
            for _ in 0..2 {
                heard.read_until(0, &mut Vec::new()).await.unwrap();
            }
            let left = json!({ "method": LEFT, "params": { "sessionId": "frame" } });
            let answer = json!({ "id": 1, "sessionId": "page", "result": 7 });
            says.write_all(format!("{left}\0{answer}\0").as_bytes()).await.unwrap();
        };
        let ask = |session| connection.call(Some(session), "Runtime.evaluate", json!({}));
        let asks = async { tokio::join!(ask("frame"), ask("page")) };
        let ((frame, page), ()) =
            tokio::time::timeout(LONGEST / 9, async { tokio::join!(asks, browser) }).await.unwrap();
        assert!(matches!(frame, Err(BrowserError::Protocol(_))), "{frame:?}");
        assert_eq!(page.unwrap(), 7);
    }
}
