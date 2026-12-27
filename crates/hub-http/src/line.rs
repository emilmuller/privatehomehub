use std::{fmt, io, sync::Arc, time::Duration};

use futures::future::BoxFuture;
use http::{
    Method,
    header::{CONNECTION, HOST, HeaderValue},
};
use hub_tasks::{spawn, timeout};
use hyper::client::conn::http1::{SendRequest, handshake};
use hyper_util::rt::TokioIo;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::Semaphore,
};

use crate::{Body, Error, Request, RequestBuilder, Response, Result};

/// Requests that wait for an answer or are still being read. The hub takes a few more from one device.
const MOST: usize = 96;
/// Long enough for the other side of the world.
const PATIENCE: Duration = Duration::from_secs(25);

/// Bytes in both directions.
pub trait Stream: AsyncRead + AsyncWrite + Send + Unpin + 'static {}
impl<S: AsyncRead + AsyncWrite + Send + Unpin + 'static> Stream for S {}

/// Gets to the hub. Whoever answers there has to have proven that it is the right one.
pub trait Dial: Send + Sync + 'static {
    fn dial(&self) -> BoxFuture<'_, io::Result<Box<dyn Stream>>>;
}

/// Asks one hub. Cheap to clone.
#[derive(Clone)]
pub struct Client(Arc<Inner>);

struct Inner {
    dial: Box<dyn Dial>,
    room: Arc<Semaphore>,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Client")
    }
}

impl Client {
    pub fn new(dial: impl Dial) -> Self {
        Self(Arc::new(Inner { dial: Box::new(dial), room: Arc::new(Semaphore::new(MOST)) }))
    }

    pub fn get(&self, url: impl AsRef<str>) -> RequestBuilder {
        self.request(Method::GET, url)
    }

    pub fn post(&self, url: impl AsRef<str>) -> RequestBuilder {
        self.request(Method::POST, url)
    }

    pub fn request(&self, method: Method, url: impl AsRef<str>) -> RequestBuilder {
        RequestBuilder::new(self.clone(), method, url.as_ref())
    }

    pub(crate) async fn send(&self, request: Request) -> Result<Response> {
        let room = self.0.room.clone().acquire_owned().await.map_err(Error::request)?;
        let request = request.into_http()?;
        let mut line = self.connect().await.map_err(Error::Unreachable)?;
        Ok(Response::new(line.send_request(request).await?, room))
    }

    async fn connect(&self) -> io::Result<SendRequest<Body>> {
        let stream = timeout(PATIENCE, self.0.dial.dial()).await.map_err(|_| io::ErrorKind::TimedOut)??;
        let (line, work) = handshake(TokioIo::new(stream)).await.map_err(io::Error::other)?;
        spawn(async move {
            if let Err(error) = work.await {
                tracing::debug!(%error, "a stream to the hub broke");
            }
        });
        Ok(line)
    }
}

impl Request {
    fn into_http(self) -> Result<http::Request<Body>> {
        let host = self.url.host_str().unwrap_or("hub");
        let host = self.url.port().map_or_else(|| host.to_owned(), |port| format!("{host}:{port}"));
        let path = &self.url[url::Position::BeforePath..url::Position::AfterQuery];
        let mut request = http::Request::builder().method(self.method).uri(path).header(HOST, host);
        if let Some(headers) = request.headers_mut() {
            headers.extend(self.headers);
            headers.insert(CONNECTION, HeaderValue::from_static("close"));
        }
        request.body(self.body.unwrap_or_default()).map_err(Error::request)
    }
}
