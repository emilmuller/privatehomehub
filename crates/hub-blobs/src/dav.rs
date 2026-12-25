//! Sending large files to WebDAV. OpenDAL can only do that with all of a file in memory.

use std::{
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use bytes::Bytes;
use futures::{StreamExt, TryStreamExt};

use crate::{ByteStream, Error, Result, WebDav, thaw::address_of};

#[derive(Clone)]
pub(crate) struct Dav {
    http: reqwest::Client,
    base: String,
    config: Arc<WebDav>,
}

impl Dav {
    pub fn new(config: &WebDav) -> Result<Self> {
        Ok(Self {
            http: reqwest::Client::builder().connect_timeout(Duration::from_secs(30)).build()?,
            base: address_of(config.url.trim_end_matches('/'), &config.prefix),
            config: Arc::new(config.clone()),
        })
    }

    /// The folder has to be there. If the content turns out to be wrong at its very end, the service never gets all
    /// of it.
    pub async fn send(&self, path: &str, len: u64, content: ByteStream) -> Result<()> {
        /// In bytes per second. Below this, the connection is as good as lost.
        const SLOWEST: u64 = 20_000;
        let broken = Arc::new(Mutex::new(None));
        let body = held_back(content).map_err({
            let broken = broken.clone();
            move |error| {
                let words = error.to_string();
                *broken.lock().unwrap_or_else(PoisonError::into_inner) = Some(error);
                std::io::Error::other(words)
            }
        });
        let sent = self
            .http
            .put(format!("{}/{path}", self.base))
            .basic_auth(&self.config.username, Some(self.config.password.expose()))
            .header(http::header::CONTENT_LENGTH, len)
            .timeout(Duration::from_secs(120 + len / SLOWEST))
            .body(reqwest::Body::wrap_stream(body))
            .send()
            .await;
        // What was wrong with the content says more than that it could not be sent.
        if let Some(error) = broken.lock().unwrap_or_else(PoisonError::into_inner).take() {
            return Err(error);
        }
        let status = sent?.status();
        if status.is_success() { Ok(()) } else { Err(Error::Refused(status.to_string())) }
    }
}

/// Only passes something on once it is clear that no error follows right after it.
fn held_back(mut content: ByteStream) -> ByteStream {
    async_stream::try_stream! {
        let mut waiting: Option<Bytes> = None;
        while let Some(bytes) = content.try_next().await? {
            if let Some(before) = waiting.replace(bytes) {
                yield before;
            }
        }
        if let Some(last) = waiting {
            yield last;
        }
    }
    .boxed()
}
