use std::time::Duration;

use eventsource_stream::Eventsource;
use futures::{Stream, StreamExt};
use hub_protocol::{AWAY, Changed};
use reqwest::Method;
use serde::de::DeserializeOwned;

use crate::{Error, Session};

/// The hub says something at least every 20 seconds. After this much silence it is out of reach.
const SILENCE: Duration = Duration::from_secs(45);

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
        self.events_and_silences("/live").inspect(move |event| {
            // Whatever it says first after connecting is about everything.
            if event.as_ref().is_ok_and(|changed: &Changed| changed.concerns(&[AWAY])) {
                let session = session.clone();
                tokio::spawn(async move {
                    if let Err(error) = session.learn_way().await {
                        tracing::debug!(%error, "the hub did not say how to find it from elsewhere");
                    }
                });
            }
        })
    }

    /// Follows a stream of events for as long as this device is signed in, through any number of connections.
    pub(crate) fn events<T: DeserializeOwned + Send + 'static>(
        &self,
        path: &'static str,
    ) -> impl Stream<Item = T> + Send + use<T> {
        self.events_and_silences(path).filter_map(|event| std::future::ready(event.ok()))
    }

    fn events_and_silences<T: DeserializeOwned + Send + 'static>(
        &self,
        path: &'static str,
    ) -> impl Stream<Item = Result<T, Error>> + Send + use<T> {
        let connections = futures::stream::unfold((self.clone(), 0u32), move |(session, failures)| async move {
            if failures > 0 {
                tokio::time::sleep(Duration::from_millis(250 << failures.min(6))).await;
            }
            let turned = session.hub().road.turned();
            match session.send(Method::GET, path, |request| request).await {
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
                    Some((events.boxed(), (session, 1)))
                }
                Err(error) if error.is_signed_out() => None,
                Err(error) => {
                    // What everything else sends goes to the new address then, too.
                    let _ = session.hub().road.look().await;
                    Some((futures::stream::once(async { Err(error) }).boxed(), (session, failures.saturating_add(1))))
                }
            }
        });
        connections.flatten().boxed()
    }
}
