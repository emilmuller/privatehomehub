//! Shows a folder as a website on this computer, so that pages in it work the way they will once they are finished.
//! Opened as files they could not load each other.
//!
//! Every folder has a name of its own, with something in it that nobody can guess, because other programs and other
//! websites could ask here too. Browsers send everything under `localhost` to the computer they run on.

use std::{
    collections::HashMap,
    convert::Infallible,
    io::SeekFrom,
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::Arc,
};

use http_body_util::{BodyExt, Full, StreamBody, combinators::UnsyncBoxBody};
use hyper::{
    Method, Request, Response, StatusCode,
    body::{Bytes, Frame, Incoming},
    header::{ACCEPT_RANGES, CACHE_CONTROL, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, HOST, LOCATION, RANGE},
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::TokioIo;
use parking_lot::Mutex;
use tokio::{
    fs::File,
    io::{AsyncReadExt, AsyncSeekExt},
    net::TcpListener,
    sync::OnceCell,
};
use uuid::Uuid;

use crate::place;

type Body = UnsyncBoxBody<Bytes, std::io::Error>;
type Folders = Arc<Mutex<HashMap<String, PathBuf>>>;

/// The names of folders, and the door to them once somebody needs it.
#[derive(Default)]
pub struct Sites {
    folders: Folders,
    port: OnceCell<u16>,
}

impl Sites {
    /// Where a folder can be seen, with a `/` at the end.
    pub async fn address(&self, folder: &Path) -> std::io::Result<String> {
        let port = self.port.get_or_try_init(|| listen(self.folders.clone())).await?;
        let mut folders = self.folders.lock();
        let known = folders.iter().find(|(_, known)| *known == folder).map(|(name, _)| name.clone());
        let name = known.unwrap_or_else(|| {
            let name = name(folder);
            folders.insert(name.clone(), folder.to_owned());
            name
        });
        Ok(format!("http://{name}.localhost:{port}/"))
    }

    /// Which folder an address belongs to, and the place in it.
    pub fn folder(&self, address: &str) -> Option<(PathBuf, String)> {
        let rest = address.strip_prefix("http://")?;
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        let folder = self.folders.lock().get(host.split_once(".localhost")?.0)?.clone();
        Some((folder, path.to_owned()))
    }
}

/// Such as `emmas-birthday-0f8a…`.
fn name(folder: &Path) -> String {
    let own = folder.file_name().map(|name| name.to_string_lossy().to_lowercase()).unwrap_or_default();
    let own: String = own.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_')).collect();
    let own: Vec<&str> = own.split([' ', '-', '_']).filter(|part| !part.is_empty()).collect();
    let own: String = own.join("-").chars().take(24).collect();
    let secret = Uuid::new_v4().simple().to_string();
    [own.trim_end_matches('-'), &secret[..20]].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("-")
}

async fn listen(folders: Folders) -> std::io::Result<u16> {
    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).await?;
    let port = listener.local_addr()?.port();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else { continue };
            let folders = folders.clone();
            tokio::spawn(async move {
                let answer = service_fn(move |request| {
                    let folders = folders.clone();
                    async move { Ok::<_, Infallible>(answer(&request, &folders).await) }
                });
                let _ = http1::Builder::new().serve_connection(TokioIo::new(stream), answer).await;
            });
        }
    });
    Ok(port)
}

async fn answer(request: &Request<Incoming>, folders: &Folders) -> Response<Body> {
    let host = request.headers().get(HOST).and_then(|host| host.to_str().ok()).unwrap_or_default();
    let folder = host.split_once(".localhost").and_then(|(name, _)| folders.lock().get(name).cloned());
    let Some(folder) = folder else { return words(StatusCode::NOT_FOUND, "There is nothing here.") };
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return words(
            StatusCode::METHOD_NOT_ALLOWED,
            "This server only serves files and doesn't accept requests that send data.",
        );
    }
    let path = percent_encoding::percent_decode_str(request.uri().path()).decode_utf8_lossy().into_owned();
    let asked = path.trim_start_matches('/').to_owned();
    let found = tokio::task::spawn_blocking(move || find(&folder, &asked)).await;
    let Ok(found) = found else { return words(StatusCode::INTERNAL_SERVER_ERROR, "This couldn't be read.") };
    match found {
        // Without it, the page would look for everything in the folder above.
        Ok(place) if place.is_dir => {
            let mut moved = words(StatusCode::TEMPORARY_REDIRECT, "");
            if let Ok(to) = format!("{}/", request.uri().path()).parse() {
                moved.headers_mut().insert(LOCATION, to);
            }
            moved
        }
        Ok(place) => {
            let range = request.headers().get(RANGE).and_then(|range| range.to_str().ok());
            let read = file(&place.path, range, *request.method() == Method::HEAD).await;
            read.unwrap_or_else(|error| words(StatusCode::NOT_FOUND, &error.to_string()))
        }
        Err(problem) => words(StatusCode::NOT_FOUND, &problem),
    }
}

struct Place {
    path: PathBuf,
    /// Asked for without a `/` at its end.
    is_dir: bool,
}

fn find(folder: &Path, asked: &str) -> Result<Place, String> {
    let path = place::inside(folder, asked)?;
    if asked.split('/').any(|part| part.eq_ignore_ascii_case(".git")) {
        return Err("Files in .git aren't part of a website.".into());
    }
    if !path.is_dir() {
        let there = path.is_file();
        return there.then_some(Place { path, is_dir: false }).ok_or_else(|| format!("There is no file {asked}."));
    }
    if !asked.is_empty() && !asked.ends_with('/') {
        return Ok(Place { path, is_dir: true });
    }
    let index = ["index.html", "index.htm"].map(|name| path.join(name)).into_iter().find(|index| index.is_file());
    let index = index
        .ok_or_else(|| format!("There is no index.html in {}.", if asked.is_empty() { "the folder" } else { asked }))?;
    Ok(Place { path: index, is_dir: false })
}

/// Pages that play something ask for parts of a file.
async fn file(path: &Path, range: Option<&str>, only_head: bool) -> std::io::Result<Response<Body>> {
    let mut file = File::open(path).await?;
    let size = file.metadata().await?.len();
    let part = range.and_then(|range| part(range, size));
    let (from, length) = part.unwrap_or((0, size));
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let is_text = mime.type_() == mime_guess::mime::TEXT || mime.subtype() == mime_guess::mime::JAVASCRIPT;
    let kind = if is_text { format!("{}; charset=utf-8", mime.essence_str()) } else { mime.essence_str().to_owned() };
    let mut response = Response::builder()
        .status(if part.is_some() { StatusCode::PARTIAL_CONTENT } else { StatusCode::OK })
        .header(CONTENT_TYPE, kind)
        .header(CONTENT_LENGTH, length)
        .header(ACCEPT_RANGES, "bytes")
        // Whoever makes a page wants to see what it looks like now.
        .header(CACHE_CONTROL, "no-store");
    if part.is_some() {
        response = response.header(CONTENT_RANGE, format!("bytes {from}-{}/{size}", from + length.max(1) - 1));
    }
    let body = if only_head {
        nothing()
    } else {
        file.seek(SeekFrom::Start(from)).await?;
        let pieces = futures::stream::try_unfold(file.take(length), |mut file| async move {
            let mut piece = Vec::with_capacity(64 * 1024);
            let read = (&mut file).take(64 * 1024).read_to_end(&mut piece).await?;
            Ok::<_, std::io::Error>((read > 0).then(|| (Frame::data(Bytes::from(piece)), file)))
        });
        StreamBody::new(pieces).boxed_unsync()
    };
    response.body(body).map_err(std::io::Error::other)
}

/// Such as `bytes=100-199`, `bytes=100-` or `bytes=-100`. Where it begins, and how long it is.
fn part(range: &str, size: u64) -> Option<(u64, u64)> {
    let (from, to) = range.strip_prefix("bytes=")?.split_once('-')?;
    let (from, to) = match (from.parse::<u64>(), to.parse::<u64>()) {
        (Ok(from), Ok(to)) => (from, to.min(size.checked_sub(1)?)),
        (Ok(from), Err(_)) => (from, size.checked_sub(1)?),
        (Err(_), Ok(last)) => (size.saturating_sub(last), size.checked_sub(1)?),
        _ => return None,
    };
    (from <= to).then(|| (from, to - from + 1))
}

fn nothing() -> Body {
    Full::default().map_err(|never| match never {}).boxed_unsync()
}

fn words(status: StatusCode, words: &str) -> Response<Body> {
    let body = Full::new(Bytes::from(words.to_owned())).map_err(|never| match never {}).boxed_unsync();
    let mut response = Response::new(body);
    *response.status_mut() = status;
    response.headers_mut().insert(CONTENT_TYPE, hyper::header::HeaderValue::from_static("text/plain; charset=utf-8"));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_of_a_file_are_understood() {
        assert_eq!(part("bytes=0-", 10), Some((0, 10)));
        assert_eq!(part("bytes=2-4", 10), Some((2, 3)));
        assert_eq!(part("bytes=2-400", 10), Some((2, 8)));
        assert_eq!(part("bytes=-3", 10), Some((7, 3)));
        assert_eq!(part("bytes=12-", 10), None);
        assert_eq!(part("bytes=0-", 0), None);
    }

    #[test]
    fn names_say_which_folder_it_is_and_cannot_be_guessed() {
        let one = name(Path::new("/home/bob/Emma's  Birthday_2027"));
        assert!(one.starts_with("emmas-birthday-2027-") && one.len() > 38, "{one}");
        assert_ne!(one, name(Path::new("/home/bob/Emma's  Birthday_2027")));
        assert_eq!(name(Path::new("/home/bob/誕生日")).len(), 20);
    }
}
