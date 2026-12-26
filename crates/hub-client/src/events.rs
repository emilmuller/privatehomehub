use std::{sync::Arc, time::Duration};

use eventsource_stream::Eventsource;
use futures::{FutureExt, Stream, StreamExt, future::BoxFuture, stream::BoxStream};
use hub_protocol::{AWAY, Changed};
use reqwest::Method;
use serde::de::DeserializeOwned;

use crate::{Error, Session, line::Line};

/// If it takes longer than this to get an answer, whoever waits is told that the hub is silent. The attempt goes on.
const SOON: Duration = Duration::from_millis(1500);
/// The hub says something at least every 20 seconds. After this much silence it is out of reach.
const SILENCE: Duration = Duration::from_secs(45);

const FIRST_PAUSE: Duration = Duration::from_millis(300);
const LONGEST_PAUSE: Duration = Duration::from_secs(16);

/// How long to wait before the next attempt. Grows slowly, so that a hub that comes back is found after about a quarter
/// of the time that it was gone.
fn pause(failures: u32) -> Duration {
    let grown = 1.25f32.powi(failures.saturating_sub(1).min(50) as i32);
    FIRST_PAUSE.mul_f32(grown).min(LONGEST_PAUSE)
}

impl Session {
    /// Hears of every change on the hub the moment it happens, for as long as the stream is read. It connects again by
    /// itself, and says that everything may have changed whenever it could have missed something. It ends when this
    /// device is signed out.
    pub fn changes(&self) -> impl Stream<Item = Changed> + Send + use<> {
        self.changes_and_silences().filter_map(|event| std::future::ready(event.ok()))
    }

    /// The same as [`changes`](Self::changes), and an error every time the hub cannot be reached in between.
    pub fn changes_and_silences(&self) -> impl Stream<Item = Result<Changed, Error>> + Send + use<> {
        let session = self.clone();
        self.line().events_and_silences("/live").inspect(move |event| {
            session.heard(event.is_ok());
            // Whatever it says first after connecting is about everything.
            if event.as_ref().is_ok_and(|changed: &Changed| changed.concerns(&[AWAY])) {
                let session = session.clone();
                tokio::spawn(async move {
                    if let Err(error) = session.line().learn_way().await {
                        tracing::debug!(%error, "the hub did not say how to find it from elsewhere");
                    }
                });
            }
        })
    }

    /// Follows a stream of events for as long as this device is signed in, through any number of connections.
    pub(crate) fn events<T: DeserializeOwned + Send + 'static>(
        &self,
        path: &str,
    ) -> impl Stream<Item = T> + Send + use<T> {
        self.line().events(path)
    }
}

impl Line {
    /// Follows a stream of events for as long as this device is signed in, through any number of connections.
    pub(crate) fn events<T: DeserializeOwned + Send + 'static>(
        &self,
        path: &str,
    ) -> impl Stream<Item = T> + Send + use<T> {
        self.events_and_silences(path).filter_map(|event| std::future::ready(event.ok()))
    }

    fn events_and_silences<T: DeserializeOwned + Send + 'static>(
        &self,
        path: &str,
    ) -> impl Stream<Item = Result<T, Error>> + Send + use<T> {
        let path: Arc<str> = path.into();
        let connect = move |path: Arc<str>, line: Line, failures: u32| async move {
            if failures > 0 {
                tokio::time::sleep(pause(failures)).await;
            }
            let turned = line.hub().road.turned();
            match line.send(false, Method::GET, &path, |request| request).await {
                Ok(response) => {
                    let bytes = Box::pin(response.bytes_stream());
                    let bytes = futures::stream::unfold((bytes, turned), |(mut bytes, mut turned)| async {
                        let next = tokio::select! {
                            next = tokio::time::timeout(SILENCE, bytes.next()) => next.ok()??,
                            // The way that this came is not the best one any more.
                            _ = turned.changed() => return None,
                        };
                        Some((next.ok()?, (bytes, turned)))
                    });
                    let events = bytes.map(Ok::<_, Error>).eventsource().filter_map(|event| {
                        std::future::ready(event.ok().and_then(|event| serde_json::from_str(&event.data).ok()).map(Ok))
                    });
                    Some((events.boxed(), (line, 1)))
                }
                Err(error) if error.is_signed_out() => None,
                Err(error) => {
                    // What everything else sends goes to the new address then, too.
                    let _ = line.hub().road.look().await;
                    Some((silence(error), (line, failures.saturating_add(1))))
                }
            }
        };
        let connections = futures::stream::unfold(Next::Connect(self.clone(), 0), move |next| {
            let (mut attempt, is_new) = match next {
                Next::Connect(line, failures) => (connect(path.clone(), line, failures).boxed(), true),
                Next::Wait(attempt) => (attempt, false),
            };
            async move {
                let connected =
                    if is_new { tokio::time::timeout(SOON, &mut attempt).await } else { Ok(attempt.as_mut().await) };
                match connected {
                    Ok(connected) => {
                        connected.map(|(events, (line, failures))| (events, Next::Connect(line, failures)))
                    }
                    Err(_) => Some((silence(Error::Unreachable), Next::Wait(attempt))),
                }
            }
        });
        connections.flatten().boxed()
    }
}

type Events<T> = BoxStream<'static, Result<T, Error>>;

/// What comes after the events of one connection.
enum Next<T> {
    /// Another one, after so many that failed.
    Connect(Line, u32),
    /// The same attempt goes on.
    Wait(BoxFuture<'static, Option<(Events<T>, (Line, u32))>>),
}

fn silence<T: Send + 'static>(error: Error) -> Events<T> {
    futures::stream::once(async { Err(error) }).boxed()
}
