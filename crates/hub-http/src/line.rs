use std::{
    fmt, io,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use futures::future::BoxFuture;
use http::{Method, header::HOST};
use hub_tasks::{spawn, timeout};
use hyper::client::conn::http1::{SendRequest, handshake};
use hyper_util::rt::TokioIo;
use rustls::ClientConfig;
use rustls_pki_types::ServerName;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::{OwnedSemaphorePermit, Semaphore},
};
use tokio_rustls::TlsConnector;

use crate::{Body, Error, Request, RequestBuilder, Response, Result};

/// Requests that wait for an answer or are still being read. The hub takes a few more from one device.
const MOST: usize = 24;
/// Lines that nobody uses and that wait for the next request.
const KEPT: usize = 8;
/// Long enough for the other side of the world.
const PATIENCE: Duration = Duration::from_secs(20);

/// Bytes in both directions.
pub trait Stream: AsyncRead + AsyncWrite + Send + Unpin + 'static {}
impl<S: AsyncRead + AsyncWrite + Send + Unpin + 'static> Stream for S {}

/// Gets to the hub.
pub trait Dial: Send + Sync + 'static {
    fn dial(&self) -> BoxFuture<'_, io::Result<Box<dyn Stream>>>;

    /// Nobody said a word on the last one, so whatever they share is not worth waiting for.
    fn is_silent(&self) {}
}

/// Asks one hub. Cheap to clone, and all copies share what is open.
#[derive(Clone)]
pub struct Client(Arc<Inner>);

struct Inner {
    dial: Box<dyn Dial>,
    tls: TlsConnector,
    /// Those that wait, or will do so when what they carry has been read.
    lines: Mutex<Vec<SendRequest<Body>>>,
    room: Arc<Semaphore>,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Client")
    }
}

impl Client {
    /// `tls` decides who may answer.
    pub fn new(dial: impl Dial, mut tls: ClientConfig) -> Self {
        // Each line speaks for itself.
        tls.alpn_protocols = vec![b"http/1.1".to_vec()];
        Self(Arc::new(Inner {
            dial: Box::new(dial),
            tls: Arc::new(tls).into(),
            lines: Mutex::default(),
            room: Arc::new(Semaphore::new(MOST)),
        }))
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
        let mut request = request.into_http()?;
        // It may have been closed at the other end just now. A new one is only tried once.
        while let Some(mut line) = self.waiting() {
            match line.try_send_request(request).await {
                Ok(answer) => return Ok(self.answered(line, answer, room)),
                Err(mut error) => match error.take_message() {
                    Some(unsent) => request = unsent,
                    None => return Err(error.into_error().into()),
                },
            }
        }
        let mut line = self.connect().await.map_err(Error::Unreachable)?;
        let answer = line.send_request(request).await?;
        Ok(self.answered(line, answer, room))
    }

    fn answered(
        &self,
        line: SendRequest<Body>,
        answer: http::Response<hyper::body::Incoming>,
        room: OwnedSemaphorePermit,
    ) -> Response {
        let mut lines = self.0.lines.lock().unwrap_or_else(PoisonError::into_inner);
        // What is still being read goes on without this.
        let too_many = (lines.len() + 1).saturating_sub(KEPT);
        lines.drain(..too_many);
        lines.push(line);
        Response::new(answer, room)
    }

    /// The one that was used last, because the others may be closed sooner.
    fn waiting(&self) -> Option<SendRequest<Body>> {
        let mut lines = self.0.lines.lock().unwrap_or_else(PoisonError::into_inner);
        lines.retain(|line| !line.is_closed());
        let index = lines.iter().rposition(SendRequest::is_ready)?;
        Some(lines.remove(index))
    }

    async fn connect(&self) -> io::Result<SendRequest<Body>> {
        let open = async {
            let stream = self.0.dial.dial().await?;
            // The key says who this is, and nobody reads the name.
            let name = ServerName::try_from("hub").map_err(io::Error::other)?;
            let stream = self.0.tls.connect(name, stream).await?;
            let (line, work) = handshake(TokioIo::new(stream)).await.map_err(io::Error::other)?;
            spawn(async move {
                if let Err(error) = work.await {
                    tracing::debug!(%error, "a line to the hub broke");
                }
            });
            Ok(line)
        };
        timeout(PATIENCE, open).await.unwrap_or_else(|_| {
            self.0.dial.is_silent();
            Err(io::ErrorKind::TimedOut.into())
        })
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
        }
        request.body(self.body.unwrap_or_default()).map_err(Error::request)
    }
}
