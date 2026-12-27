use bytes::Bytes;
use futures::{Stream, StreamExt, stream};
use http::{HeaderMap, StatusCode, response::Parts};
use http_body::Body;
use http_body_util::{BodyExt, Either, Full};
use hyper::body::Incoming;
use serde::de::DeserializeOwned;
use tokio::sync::OwnedSemaphorePermit;

use crate::{Error, Result};

/// What the hub answers.
#[derive(Debug)]
pub struct Response {
    head: Parts,
    body: Either<Incoming, Full<Bytes>>,
    /// Somebody else may ask when this has been read.
    _room: Option<OwnedSemaphorePermit>,
}

impl From<http::Response<Bytes>> for Response {
    /// An answer that did not come from the hub just now.
    fn from(answer: http::Response<Bytes>) -> Self {
        let (head, body) = answer.into_parts();
        Self { head, body: Either::Right(Full::new(body)), _room: None }
    }
}

impl Response {
    pub(crate) fn new(answer: http::Response<Incoming>, room: OwnedSemaphorePermit) -> Self {
        let (head, body) = answer.into_parts();
        let has_more = !body.is_end_stream();
        Self { head, body: Either::Left(body), _room: has_more.then_some(room) }
    }

    pub fn status(&self) -> StatusCode {
        self.head.status
    }

    pub fn headers(&self) -> &HeaderMap {
        &self.head.headers
    }

    /// How much there is to read, if the hub says so.
    pub fn content_length(&self) -> Option<u64> {
        self.body.size_hint().exact()
    }

    /// The next piece, or nothing at the end.
    pub async fn chunk(&mut self) -> Result<Option<Bytes>> {
        while let Some(frame) = self.body.frame().await {
            let frame = frame.map_err(|error| match error.downcast() {
                Ok(error) => Error::Broken(*error),
                Err(error) => Error::Decode(error.to_string()),
            })?;
            if let Ok(piece) = frame.into_data() {
                return Ok(Some(piece));
            }
        }
        Ok(None)
    }

    pub fn bytes_stream(self) -> impl Stream<Item = Result<Bytes>> + Send + use<> {
        stream::unfold(Some(self), |response| async {
            let mut response = response?;
            match response.chunk().await {
                Ok(piece) => Some((Ok(piece?), Some(response))),
                Err(error) => Some((Err(error), None)),
            }
        })
        .boxed()
    }

    pub async fn bytes(mut self) -> Result<Bytes> {
        let first = self.chunk().await?.unwrap_or_default();
        let Some(second) = self.chunk().await? else { return Ok(first) };
        let mut all = Vec::from(first);
        all.extend_from_slice(&second);
        while let Some(more) = self.chunk().await? {
            all.extend_from_slice(&more);
        }
        Ok(all.into())
    }

    pub async fn text(self) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.bytes().await?).into_owned())
    }

    pub async fn json<T: DeserializeOwned>(self) -> Result<T> {
        serde_json::from_slice(&self.bytes().await?).map_err(|error| Error::Decode(error.to_string()))
    }
}
