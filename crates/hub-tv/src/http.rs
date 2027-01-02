//! Short questions to devices over HTTP, and the other way round: [`Ear`] hears when one of them has news.

use std::{
    collections::HashMap,
    convert::Infallible,
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{Arc, Weak},
    time::Duration,
};

use bytes::Bytes;
use http_body_util::{BodyExt, Empty, Full, Limited};
use hyper::{
    Method, Request, Response, StatusCode,
    body::Incoming,
    header::{CONNECTION, HOST, HeaderMap, HeaderName, HeaderValue},
    service::service_fn,
};
use hyper_util::rt::TokioIo;
use parking_lot::Mutex;
use tokio::{
    net::{TcpListener, TcpStream, UdpSocket, lookup_host},
    sync::{Notify, Semaphore},
    task::AbortHandle,
    time::timeout,
};
use url::Url;
use uuid::Uuid;

use crate::{Problem, Result, strange};

/// A device at home answers within milliseconds, or not at all.
const PATIENCE: Duration = Duration::from_secs(5);
const LARGEST: usize = 4 * 1024 * 1024;
/// More than all devices of a home have to say at once.
const MOST_AT_ONCE: usize = 64;

pub(crate) struct Answer {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Bytes,
}

impl Answer {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// Connects with a device, without waiting long for one that is off.
pub(crate) async fn connect(address: SocketAddr) -> Result<TcpStream> {
    let stream = timeout(PATIENCE, TcpStream::connect(address)).await;
    let stream = stream.map_err(|_| Problem::Silent)?.map_err(|_| Problem::Silent)?;
    // A button has to be there at once.
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

pub(crate) async fn get(address: &str) -> Result<Answer> {
    ask(Method::GET, address, &[], String::new()).await
}

/// Gets the picture of what is playing from the device itself.
pub async fn picture(address: &str) -> Result<Bytes> {
    let answer = get(address).await?;
    if answer.status == StatusCode::OK { Ok(answer.body) } else { Err(strange(answer.status)) }
}

/// Asks one thing. Every answer is fine, also one that says no.
pub(crate) async fn ask(method: Method, address: &str, headers: &[(&str, &str)], body: String) -> Result<Answer> {
    let url = Url::parse(address).map_err(strange)?;
    let (Some(host), Some(port)) = (url.host_str(), url.port_or_known_default()) else {
        return Err(strange(format!("{address} isn't an address")));
    };
    let host = host.trim_matches(['[', ']']);
    let at = lookup_host((host, port)).await.ok().and_then(|mut all| all.next()).ok_or(Problem::Silent)?;
    let path = url.query().map_or_else(|| url.path().to_owned(), |query| format!("{}?{query}", url.path()));
    let mut request = Request::builder().method(method).uri(path).header(CONNECTION, "close");
    request = request.header(HOST, format!("{}:{port}", url.host_str().unwrap_or_default()));
    for (name, value) in headers {
        let name = HeaderName::try_from(*name).map_err(strange)?;
        request = request.header(name, HeaderValue::try_from(*value).map_err(strange)?);
    }
    let request = request.body(Full::new(Bytes::from(body))).map_err(strange)?;
    let all = async {
        let stream = connect(at).await?;
        let (mut line, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.map_err(strange)?;
        let connection = Lasts(tokio::spawn(connection).abort_handle());
        let (parts, body) = line.send_request(request).await.map_err(|_| Problem::Lost)?.into_parts();
        let body = Limited::new(body, LARGEST).collect().await.map_err(strange)?.to_bytes();
        drop(connection);
        Ok(Answer { status: parts.status, headers: parts.headers, body })
    };
    timeout(PATIENCE, all).await.map_err(|_| Problem::Silent)?
}

/// A task that is over when nobody needs it any more.
#[derive(Debug)]
pub(crate) struct Lasts(pub AbortHandle);

impl Drop for Lasts {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// The address of this computer as a device sees it.
pub async fn own_address(towards: IpAddr) -> Option<IpAddr> {
    let socket = UdpSocket::bind((if towards.is_ipv4() { "0.0.0.0" } else { "::" }, 0)).await.ok()?;
    // Nothing is sent by that.
    socket.connect((towards, 9)).await.ok()?;
    Some(socket.local_addr().ok()?.ip())
}

/// Hears from devices that something is new. What it is, they are asked then, so nothing that they say here is believed or
/// even read.
#[derive(Debug)]
pub struct Ear {
    port: u16,
    listeners: Mutex<HashMap<Uuid, Weak<Notify>>>,
}

impl Ear {
    /// Listens for as long as somebody has it.
    pub async fn open() -> io::Result<Arc<Self>> {
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
        let ear = Arc::new(Self { port: listener.local_addr()?.port(), listeners: Mutex::default() });
        tokio::spawn(listen(listener, Arc::downgrade(&ear)));
        Ok(ear)
    }

    /// An address that `device` can say something to, and who hears it.
    pub(crate) async fn listen(&self, device: IpAddr) -> Option<(String, Arc<Notify>)> {
        let own = own_address(device).await?;
        // Nobody can guess it.
        let (id, heard) = (Uuid::new_v4(), Arc::new(Notify::new()));
        let mut listeners = self.listeners.lock();
        listeners.retain(|_, one| one.strong_count() > 0);
        listeners.insert(id, Arc::downgrade(&heard));
        Some((format!("http://{}/{id}", SocketAddr::new(own, self.port)), heard))
    }

    fn hear(&self, path: &str) -> StatusCode {
        let id = path.trim_start_matches('/').parse::<Uuid>().ok();
        let heard = id.and_then(|id| self.listeners.lock().get(&id).and_then(Weak::upgrade));
        match heard {
            Some(heard) => {
                heard.notify_one();
                StatusCode::OK
            }
            // The device stops saying it then.
            None => StatusCode::PRECONDITION_FAILED,
        }
    }
}

async fn listen(listener: TcpListener, ear: Weak<Ear>) {
    let free = Arc::new(Semaphore::new(MOST_AT_ONCE));
    loop {
        let accepted = timeout(Duration::from_secs(60), listener.accept()).await;
        if ear.strong_count() == 0 {
            return;
        }
        let Ok(Ok((stream, _))) = accepted else { continue };
        let Ok(place) = free.clone().try_acquire_owned() else { continue };
        let ear = ear.clone();
        tokio::spawn(async move {
            let answer = service_fn(async |request: Request<Incoming>| {
                let status = ear.upgrade().map_or(StatusCode::GONE, |ear| ear.hear(request.uri().path()));
                let mut answer = Response::new(Empty::<Bytes>::new());
                *answer.status_mut() = status;
                Ok::<_, Infallible>(answer)
            });
            let serve = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream), answer);
            let _ = timeout(PATIENCE, serve).await;
            drop(place);
        });
    }
}
