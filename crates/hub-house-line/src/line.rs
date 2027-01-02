use std::{
    collections::HashMap,
    io,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use interprocess::local_socket::{
    ListenerOptions, Name,
    tokio::{Listener, Stream, prelude::*},
};
use parking_lot::Mutex;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines, ReadHalf, WriteHalf, split},
    sync::{mpsc, oneshot},
    time::timeout,
};

use crate::{Ask, Asked, News, Told};

/// A device that sleeps answers when it wakes up. Nobody waits longer than this.
const PATIENCE: Duration = Duration::from_secs(60);
/// Years of history on a small computer take their time.
const PATIENCE_WITH_COPIES: Duration = Duration::from_secs(1800);

#[derive(Debug, thiserror::Error)]
pub enum LineError {
    /// In words for people.
    #[error("{0}")]
    Refused(String),
    #[error("The smart home isn't running")]
    Gone,
    #[error("The smart home doesn't answer")]
    Silent,
    #[error("The smart home answered something that can't be understood: {0}")]
    Strange(#[from] serde_json::Error),
}

type Answer = Result<Value, String>;
/// None when the line is cut.
type Waiting = Arc<Mutex<Option<HashMap<u64, oneshot::Sender<Answer>>>>>;

/// The hub's end of the line. It ends when the last copy is dropped.
#[derive(Debug, Clone)]
pub struct Line {
    says: mpsc::UnboundedSender<Asked>,
    waiting: Waiting,
    next: Arc<AtomicU64>,
}

/// Calls the smart home that keeps its data in this folder. Its news come until the line is cut.
pub async fn call(folder: &Path) -> io::Result<(Line, mpsc::UnboundedReceiver<News>)> {
    let (hears, writes) = split(Stream::connect(name(folder)?).await?);
    let (says, said) = mpsc::unbounded_channel();
    let (tells, news) = mpsc::unbounded_channel();
    let waiting: Waiting = Arc::new(Mutex::new(Some(HashMap::new())));
    let wait = waiting.clone();
    tokio::spawn(async move {
        let mut lines = BufReader::new(hears).lines();
        tokio::select! {
            () = write_all(writes, said) => {}
            () = async {
                while let Some(told) = read(&mut lines).await {
                    match told {
                        Told::Answer { id, problem, answer } => {
                            let waits = wait.lock().as_mut().and_then(|waiting| waiting.remove(&id));
                            if let Some(waits) = waits {
                                let _ = waits.send(problem.map_or(Ok(answer), Err));
                            }
                        }
                        Told::News(news) => drop(tells.send(news)),
                    }
                }
            } => {}
        }
        // Whoever still waits hears at once that nothing comes any more.
        *wait.lock() = None;
    });
    Ok((Line { says, waiting, next: Arc::default() }, news))
}

impl Line {
    pub async fn ask<T: DeserializeOwned>(&self, ask: &Ask) -> Result<T, LineError> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (answers, answer) = oneshot::channel();
        self.waiting.lock().as_mut().ok_or(LineError::Gone)?.insert(id, answers);
        let asked = Asked { id, ask: serde_json::to_value(ask)? };
        debug_assert!(asked.ask.get("id").is_none(), "the id of the message is in the same place");
        self.says.send(asked).map_err(|_| LineError::Gone)?;
        let patience = if matches!(ask, Ask::Copy { .. }) { PATIENCE_WITH_COPIES } else { PATIENCE };
        match timeout(patience, answer).await {
            Ok(Ok(answer)) => Ok(serde_json::from_value(answer.map_err(LineError::Refused)?)?),
            Ok(Err(_)) => Err(LineError::Gone),
            Err(_) => {
                self.waiting.lock().as_mut().and_then(|waiting| waiting.remove(&id));
                Err(LineError::Silent)
            }
        }
    }
}

/// Where the smart home waits for calls. There is only one for each folder, so it also keeps two programs from running
/// the same home.
pub struct Door(Listener);

impl Door {
    /// None if the smart home in this folder is running already.
    pub async fn open(folder: &Path) -> io::Result<Option<Self>> {
        if Stream::connect(name(folder)?).await.is_ok() {
            return Ok(None);
        }
        let options = ListenerOptions::new().name(name(folder)?);
        // A program that ended suddenly leaves its file behind.
        #[cfg(unix)]
        let options = options.try_overwrite(true);
        Ok(Some(Self(options.create_tokio()?)))
    }

    /// The next one who calls.
    pub async fn wait(&self) -> io::Result<Caller> {
        let (hears, writes) = split(self.0.accept().await?);
        let (says, said) = mpsc::unbounded_channel();
        tokio::spawn(write_all(writes, said));
        Ok(Caller { lines: BufReader::new(hears).lines(), says })
    }
}

/// Somebody who has called the smart home. They hear nothing before they have asked for something. On Windows, that
/// takes the right to write, which other users of the computer don't have.
pub struct Caller {
    lines: Lines<BufReader<ReadHalf<Stream>>>,
    says: mpsc::UnboundedSender<Told>,
}

/// Where an answer goes.
pub struct Reply {
    id: u64,
    says: mpsc::UnboundedSender<Told>,
}

impl Reply {
    /// Or why it didn't work, in words for people.
    pub fn send(self, answer: Result<Value, String>) {
        let (problem, answer) = match answer {
            Ok(answer) => (None, answer),
            Err(problem) => (Some(problem), Value::Null),
        };
        let _ = self.says.send(Told::Answer { id: self.id, problem, answer });
    }
}

impl Caller {
    /// What they ask next, and where the answer goes. None when they are gone.
    pub async fn next(&mut self) -> Option<(Ask, Reply)> {
        loop {
            let Asked { id, ask } = read(&mut self.lines).await?;
            let reply = Reply { id, says: self.says.clone() };
            match serde_json::from_value(ask) {
                Ok(ask) => return Some((ask, reply)),
                Err(error) => {
                    tracing::warn!(%error, "The hub asked something that this version doesn't know");
                    reply.send(Err("Not available until the smart home is updated".into()));
                }
            }
        }
    }

    pub fn news(&self) -> impl Fn(News) -> bool + Send + 'static {
        let says = self.says.clone();
        move |news| says.send(Told::News(news)).is_ok()
    }
}

/// The next message. What can't be read is left out. None when the other one is gone.
async fn read<T: DeserializeOwned>(lines: &mut Lines<BufReader<ReadHalf<Stream>>>) -> Option<T> {
    loop {
        let line = lines.next_line().await.ok().flatten()?;
        match serde_json::from_str(&line) {
            Ok(message) => return Some(message),
            Err(error) => tracing::warn!(%error, "A message on the line to the smart home can't be read"),
        }
    }
}

/// Until nobody has anything to say any more, or the other one is gone.
async fn write_all(mut to: WriteHalf<Stream>, mut said: mpsc::UnboundedReceiver<impl Serialize>) {
    while let Some(message) = said.recv().await {
        let mut text = match serde_json::to_vec(&message) {
            Ok(text) => text,
            Err(error) => {
                tracing::error!(%error, "A message for the line to the smart home can't be written");
                continue;
            }
        };
        text.push(b'\n');
        if to.write_all(&text).await.is_err() || to.flush().await.is_err() {
            return;
        }
    }
}

fn name(folder: &Path) -> io::Result<Name<'static>> {
    #[cfg(unix)]
    return folder.join("line").to_fs_name::<interprocess::local_socket::GenericFilePath>();
    // Pipes on Windows are not in a folder. The path tells them apart, without what a name must not contain.
    #[cfg(windows)]
    {
        let path = std::path::absolute(folder)?.to_string_lossy().to_lowercase();
        let path: Vec<char> = path.chars().map(|letter| if letter.is_alphanumeric() { letter } else { '-' }).collect();
        let end: String = path[path.len().saturating_sub(180)..].iter().collect();
        format!("homehub-smart-home-{end}").to_ns_name::<interprocess::local_socket::GenericNamespaced>()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::Row;

    #[tokio::test]
    async fn the_hub_asks_and_hears() {
        let folder = tempfile::tempdir().unwrap();
        let door = Door::open(folder.path()).await.unwrap().unwrap();
        assert!(Door::open(folder.path()).await.unwrap().is_none(), "there is only one");
        let answers = tokio::spawn(async move {
            // The first call was the one that looked whether there is somebody already.
            let mut caller = loop {
                let mut caller = door.wait().await.unwrap();
                if let Some((Ask::Follow, reply)) = caller.next().await {
                    reply.send(Ok(Value::Null));
                    break caller;
                }
            };
            let row = Row { key: "lamp".into(), is_on: Some(true), ..Row::default() };
            assert!(caller.news()(News::All { rows: vec![row] }));
            while let Some((ask, reply)) = caller.next().await {
                match ask {
                    Ask::Rename { name, .. } => reply.send(Ok(name.into())),
                    _ => reply.send(Err("The lamp is broken".into())),
                }
            }
        });
        let (line, mut news) = call(folder.path()).await.unwrap();
        line.ask::<()>(&Ask::Follow).await.unwrap();
        let News::All { rows } = news.recv().await.unwrap() else { panic!("all of them come first") };
        assert_eq!((rows[0].key.as_str(), rows[0].is_on), ("lamp", Some(true)));

        let device = uuid::Uuid::nil();
        let name: String =
            line.ask(&Ask::Rename { row: device.to_string(), name: "Reading lamp".into() }).await.unwrap();
        assert_eq!(name, "Reading lamp");
        let refused = line.ask::<()>(&Ask::Look { device }).await.unwrap_err();
        assert_eq!(refused.to_string(), "The lamp is broken");

        // A newer hub asks for something that this smart home has never heard of.
        let (answers_new, answer) = oneshot::channel();
        line.waiting.lock().as_mut().unwrap().insert(1000, answers_new);
        line.says.send(Asked { id: 1000, ask: json!({ "ask": "teleport" }) }).unwrap();
        assert!(answer.await.unwrap().unwrap_err().contains("updated"));

        answers.abort();
        let _ = answers.await;
        assert!(news.recv().await.is_none());
        assert!(matches!(line.ask::<()>(&Ask::Follow).await, Err(LineError::Gone)));
    }

    #[test]
    fn news_from_the_future_are_only_unknown() {
        assert_eq!(serde_json::from_value::<News>(json!({ "news": "aliens" })).unwrap(), News::Other);
    }
}
