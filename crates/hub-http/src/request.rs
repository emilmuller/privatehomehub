use std::{
    fmt,
    pin::Pin,
    task::{Context, Poll},
};

use bytes::Bytes;
use futures::{Stream, StreamExt, TryStreamExt, stream::BoxStream};
use http::{
    HeaderMap, HeaderName, HeaderValue, Method,
    header::{CONTENT_TYPE, HeaderName as Name},
};
use http_body::{Frame, SizeHint};
use serde::Serialize;
use url::Url;

use crate::{Client, Error, Response, Result};

type Trouble = Box<dyn std::error::Error + Send + Sync>;

/// What a request carries.
#[derive(Default)]
pub struct Body(Carries);

enum Carries {
    Whole(Bytes),
    Pieces(BoxStream<'static, Result<Bytes, Trouble>>),
}

impl Default for Carries {
    fn default() -> Self {
        Self::Whole(Bytes::new())
    }
}

impl Body {
    /// Something that is made or read while it is sent.
    pub fn wrap_stream<E: Into<Trouble> + 'static>(
        pieces: impl Stream<Item = Result<impl Into<Bytes> + 'static, E>> + Send + 'static,
    ) -> Self {
        Self(Carries::Pieces(pieces.map_ok(Into::into).map_err(Into::into).boxed()))
    }

    /// Nothing if it is made while it is sent.
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match &self.0 {
            Carries::Whole(bytes) => Some(bytes),
            Carries::Pieces(_) => None,
        }
    }
}

impl<T: Into<Bytes>> From<T> for Body {
    fn from(bytes: T) -> Self {
        Self(Carries::Whole(bytes.into()))
    }
}

impl fmt::Debug for Body {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Body")
    }
}

impl http_body::Body for Body {
    type Data = Bytes;
    type Error = Trouble;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, Trouble>>> {
        match &mut self.0 {
            Carries::Whole(bytes) if bytes.is_empty() => Poll::Ready(None),
            Carries::Whole(bytes) => Poll::Ready(Some(Ok(Frame::data(std::mem::take(bytes))))),
            Carries::Pieces(pieces) => pieces.poll_next_unpin(cx).map_ok(Frame::data),
        }
    }

    fn is_end_stream(&self) -> bool {
        matches!(&self.0, Carries::Whole(bytes) if bytes.is_empty())
    }

    fn size_hint(&self) -> SizeHint {
        match &self.0 {
            Carries::Whole(bytes) => SizeHint::with_exact(bytes.len() as u64),
            Carries::Pieces(_) => SizeHint::default(),
        }
    }
}

#[derive(Debug)]
pub struct Request {
    pub(crate) method: Method,
    pub(crate) url: Url,
    pub(crate) headers: HeaderMap,
    pub(crate) body: Option<Body>,
}

impl Request {
    pub fn url(&self) -> &Url {
        &self.url
    }

    pub fn body(&self) -> Option<&Body> {
        self.body.as_ref()
    }
}

/// A request that is being put together. What is wrong with it shows when it is sent.
#[derive(Debug)]
#[must_use = "it is not sent yet"]
pub struct RequestBuilder {
    client: Client,
    request: Result<Request>,
}

impl RequestBuilder {
    pub(crate) fn new(client: Client, method: Method, url: &str) -> Self {
        let request = url.parse().map(|url| Request { method, url, headers: HeaderMap::new(), body: None });
        Self { client, request: request.map_err(Error::request) }
    }

    fn with(mut self, change: impl FnOnce(&mut Request) -> Result<()>) -> Self {
        self.request = self.request.and_then(|mut request| change(&mut request).map(|()| request));
        self
    }

    pub fn header<K, V>(self, name: K, value: V) -> Self
    where
        HeaderName: TryFrom<K, Error: Into<http::Error>>,
        HeaderValue: TryFrom<V, Error: Into<http::Error>>,
    {
        self.with(|request| {
            let name = Name::try_from(name).map_err(|error| Error::request(error.into()))?;
            let value = HeaderValue::try_from(value).map_err(|error| Error::request(error.into()))?;
            request.headers.append(name, value);
            Ok(())
        })
    }

    pub fn query(self, query: &(impl Serialize + ?Sized)) -> Self {
        self.with(|request| {
            let more = serde_urlencoded::to_string(query).map_err(Error::request)?;
            if !more.is_empty() {
                let all = request.url.query().filter(|query| !query.is_empty()).map(|query| format!("{query}&{more}"));
                request.url.set_query(Some(&all.unwrap_or(more)));
            }
            Ok(())
        })
    }

    pub fn body(self, body: impl Into<Body>) -> Self {
        self.with(|request| {
            request.body = Some(body.into());
            Ok(())
        })
    }

    pub fn json(self, body: &(impl Serialize + ?Sized)) -> Self {
        self.with(|request| {
            request.body = Some(serde_json::to_vec(body).map_err(Error::request)?.into());
            request.headers.entry(CONTENT_TYPE).or_insert(HeaderValue::from_static("application/json"));
            Ok(())
        })
    }

    pub fn build(self) -> Result<Request> {
        self.request
    }

    pub async fn send(self) -> Result<Response> {
        self.client.send(self.request?).await
    }
}
