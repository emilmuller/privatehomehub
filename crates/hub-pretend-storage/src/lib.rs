//! A storage service on this computer that speaks S3, with Amazon's Deep Archive, and WebDAV.
//!
//! It is as curious as a real one could be: it remembers every byte that it was ever sent, so a test can look for
//! something that nobody but the family should be able to read. It takes any login, and everything is gone when it ends.

mod dav;
mod s3;

use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use axum::{
    Router,
    body::to_bytes,
    extract::{Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use bytes::Bytes;
use hub_protocol::{PlaceConfig, S3, Secret, WebDav};
use percent_encoding::percent_decode_str;

const BUCKET: &str = "bucket";

/// Runs until it is dropped.
pub struct Storage {
    address: String,
    kept: Shared,
    server: tokio::task::JoinHandle<()>,
}

/// A request as it arrived.
#[derive(Clone, Debug)]
pub struct Received {
    pub method: Method,
    /// With everything after the question mark, and without the percent encoding.
    pub address: String,
    pub headers: HeaderMap,
    pub body: Bytes,
}

type Shared = Arc<Mutex<Kept>>;

#[derive(Default)]
struct Kept {
    received: Vec<Received>,
    files: BTreeMap<String, File>,
    /// Files that arrive in pieces.
    uploads: HashMap<String, Upload>,
}

struct File {
    content: Bytes,
    class: Option<String>,
    thaw: Thaw,
}

#[derive(Clone, Copy, PartialEq)]
enum Thaw {
    /// Not asked for, or never frozen.
    None,
    Ordered,
    Ready,
}

#[derive(Default)]
struct Upload {
    class: Option<String>,
    pieces: BTreeMap<u32, Bytes>,
}

impl File {
    fn new(content: Bytes, class: Option<String>) -> Self {
        Self { content, class, thaw: Thaw::None }
    }

    fn is_frozen(&self) -> bool {
        self.thaw != Thaw::Ready && matches!(self.class.as_deref(), Some("DEEP_ARCHIVE" | "GLACIER"))
    }
}

fn lock(kept: &Shared) -> MutexGuard<'_, Kept> {
    kept.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Storage {
    pub async fn start() -> std::io::Result<Self> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let address = format!("http://{}", listener.local_addr()?);
        let kept = Shared::default();
        let app = Router::new().fallback(answer).with_state(kept.clone());
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Ok(Self { address, kept, server })
    }

    /// A folder of the S3 bucket. `class` is a storage class such as `DEEP_ARCHIVE`.
    pub fn s3(&self, folder: &str, class: Option<&str>) -> PlaceConfig {
        PlaceConfig::S3(S3 {
            endpoint: Some(self.address.clone()),
            region: "us-east-1".into(),
            bucket: BUCKET.into(),
            prefix: folder.into(),
            access_key_id: "someone".into(),
            secret_access_key: Secret::new("the password of the storage service"),
            storage_class: class.map(Into::into),
        })
    }

    pub fn web_dav(&self, folder: &str) -> PlaceConfig {
        PlaceConfig::WebDav(WebDav {
            url: format!("{}/{DAV}", self.address),
            username: "someone".into(),
            password: Secret::new("the password of the storage service"),
            prefix: folder.into(),
        })
    }

    /// Every request there ever was.
    pub fn received(&self) -> Vec<Received> {
        lock(&self.kept).received.clone()
    }

    /// Everything that is there now, by its full name. Names begin with `bucket/` or `dav/`.
    pub fn files(&self) -> BTreeMap<String, Bytes> {
        lock(&self.kept).files.iter().map(|(name, file)| (name.clone(), file.content.clone())).collect()
    }
}

/// Looking for what the service can read.
impl Storage {
    /// Everything that a curious service could make out: any of `secrets` in whatever it was sent, and any file that is
    /// not sealed. Empty if all is well.
    pub fn readable(&self, secrets: &[&str]) -> Vec<String> {
        let mut found = Vec::new();
        for request in self.received() {
            let headers =
                request.headers.values().flat_map(|value| [value.as_bytes(), b"\n"]).collect::<Vec<_>>().concat();
            for (what, sent) in
                [("address", request.address.as_bytes()), ("headers", &headers[..]), ("content", &request.body[..])]
            {
                for secret in secrets.iter().filter(|secret| contains(sent, secret.as_bytes())) {
                    found.push(format!("{secret:?} is in the {what} of {} {}", request.method, request.address));
                }
            }
        }
        for (name, content) in self.files() {
            if !is_noise(&content) {
                found.push(format!("{name} is not sealed"));
            }
        }
        found
    }
}

fn contains(content: &[u8], part: &[u8]) -> bool {
    content.windows(part.len()).any(|window| window == part)
}

/// Whether every byte is about as frequent as any other, as in sealed content. Photos and compressed files are not even
/// close to this. Below some size nobody can tell.
fn is_noise(content: &[u8]) -> bool {
    const ENOUGH: usize = 4096;
    // Piece by piece, because a small part that isn't sealed would disappear among the rest.
    content.chunks_exact(ENOUGH).all(|part| {
        let mut counts = [0u32; 256];
        for byte in part {
            counts[usize::from(*byte)] += 1;
        }
        let usual = ENOUGH as f64 / 256.0;
        let deviation: f64 = counts.iter().map(|count| (f64::from(*count) - usual).powi(2) / usual).sum();
        // For noise this is 255 on average. More than 480 happens once in 10^15 times.
        deviation < 480.0
    })
}

impl Drop for Storage {
    fn drop(&mut self) {
        self.server.abort();
    }
}

/// What the addresses of WebDAV begin with.
const DAV: &str = "dav";

async fn answer(State(kept): State<Shared>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, usize::MAX).await else { return StatusCode::BAD_REQUEST.into_response() };
    let mut kept = lock(&kept);
    kept.received.push(Received {
        method: parts.method.clone(),
        address: decoded(&parts.uri.to_string()),
        headers: parts.headers.clone(),
        body: body.clone(),
    });
    let name = decoded(parts.uri.path().trim_start_matches('/'));
    if name == DAV || name.starts_with(&format!("{DAV}/")) {
        return dav::answer(&mut kept, &parts, &name, body);
    }
    let query: HashMap<String, String> =
        url::form_urlencoded::parse(parts.uri.query().unwrap_or_default().as_bytes()).into_owned().collect();
    s3::answer(&mut kept, &parts, &name, &query, body)
}

fn decoded(address: &str) -> String {
    percent_decode_str(address).decode_utf8_lossy().into_owned()
}

/// All of a file, or the part that was asked for.
fn give(content: &Bytes, headers: &HeaderMap) -> Response {
    let len = content.len();
    let wanted = headers.get(header::RANGE).and_then(|range| wanted(range.to_str().ok()?, len));
    match wanted {
        Some(range) => {
            let place = format!("bytes {}-{}/{len}", range.start, range.end - 1);
            (StatusCode::PARTIAL_CONTENT, [(header::CONTENT_RANGE, place)], content.slice(range)).into_response()
        }
        None if headers.contains_key(header::RANGE) => StatusCode::RANGE_NOT_SATISFIABLE.into_response(),
        None => content.clone().into_response(),
    }
}

fn wanted(range: &str, len: usize) -> Option<Range<usize>> {
    let (start, end) = range.strip_prefix("bytes=")?.split_once('-')?;
    let start = start.parse().ok()?;
    let end = if end.is_empty() { len } else { len.min(end.parse::<usize>().ok()? + 1) };
    (start < end).then_some(start..end)
}

fn xml(status: StatusCode, content: String) -> Response {
    let content = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>{content}");
    (status, [(header::CONTENT_TYPE, "application/xml")], content).into_response()
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    #[tokio::test]
    async fn what_is_not_sealed_is_found() {
        let service = Storage::start().await.unwrap();
        let mut connection = tokio::net::TcpStream::connect(&service.address["http://".len()..]).await.unwrap();
        let content = "Dear diary. ".repeat(500);
        let head = "PUT /bucket/Anna%27s%20diary.txt HTTP/1.1\r\nHost: here\r\nConnection: close\r\nX-Who: Anna";
        let request = format!("{head}\r\nContent-Length: {}\r\n\r\n{content}", content.len());
        connection.write_all(request.as_bytes()).await.unwrap();
        connection.read_to_end(&mut Vec::new()).await.unwrap();
        let found = service.readable(&["Anna's diary", "Anna", "Dear diary", "Emil"]);
        let name = "PUT /bucket/Anna's diary.txt";
        assert_eq!(
            found,
            [
                format!("\"Anna's diary\" is in the address of {name}"),
                format!("\"Anna\" is in the address of {name}"),
                format!("\"Anna\" is in the headers of {name}"),
                format!("\"Dear diary\" is in the content of {name}"),
                "bucket/Anna's diary.txt is not sealed".into(),
            ]
        );
    }

    #[test]
    fn text_and_photos_are_not_noise() {
        let mut state = 1u64;
        let mut noise = |len: usize| -> Vec<u8> {
            // SplitMix64.
            let next = || {
                state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
                let mut z = state;
                z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
                (z ^ (z >> 31)) as u8
            };
            std::iter::repeat_with(next).take(len).collect()
        };
        assert!(is_noise(&noise(4_000_000)));
        let text = b"Dear diary, nobody else may read this. ".repeat(110);
        assert!(!is_noise(&[noise(8192), text].concat()));
        assert!(!is_noise(&[noise(8192), vec![0; 4096]].concat()));
        // Photos have a zero after every 255, and rather more small numbers.
        let photo: Vec<u8> = noise(4096).into_iter().map(|byte| if byte < 40 { byte / 2 } else { byte }).collect();
        assert!(!is_noise(&photo));
    }
}
