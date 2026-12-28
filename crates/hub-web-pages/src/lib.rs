//! The files of the pages that the hub has for browsers: the app, and the page for guests of meetings.
//!
//! The page for guests is a part of the hub. The app is much larger and is built for itself, so it comes beside the
//! hub as one file, which [`pack`] makes. What gets smaller by it is in there only compressed, since browsers take it
//! that way.
//!
//! All of it is the same for everybody, and says nothing about the home.

use std::{
    collections::HashMap,
    fs,
    io::{self, Read, Write},
    path::Path,
};

use axum::{
    body::Body,
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use bytes::Bytes;
use data_encoding::HEXLOWER;

/// How the names of compressed files end.
const PACKED: &str = ".br";
/// What a browser gets for the address of the page alone.
const FIRST: &str = "index.html";
/// No file of a page is larger once it is unpacked.
const LARGEST: u64 = 512 << 20;

/// The files of one page.
#[derive(Debug)]
pub struct Pages {
    files: HashMap<String, File>,
    /// What a browser may do with them.
    may: HeaderValue,
}

#[derive(Debug)]
struct File {
    content: Bytes,
    is_packed: bool,
    /// Another one for other content.
    tag: String,
}

impl Pages {
    /// `may` is what a browser may do with the page, in the words of `Content-Security-Policy`.
    pub fn of(files: impl IntoIterator<Item = (String, Bytes)>, may: &'static str) -> Self {
        let files = files.into_iter().map(|(name, content)| {
            let tag = HEXLOWER.encode(&hub_primitives::sha256(&content)[..12]);
            match name.strip_suffix(PACKED) {
                Some(name) => (name.to_owned(), File { content, is_packed: true, tag }),
                None => (name, File { content, is_packed: false, tag }),
            }
        });
        Self { files: files.collect(), may: HeaderValue::from_static(may) }
    }

    /// Reads what [`pack`] has made, or a folder with the files.
    pub fn read(from: &Path, may: &'static str) -> io::Result<Self> {
        let files = if from.is_dir() { in_folder(from)? } else { in_package(from)? };
        if !files.iter().any(|(name, _)| name.trim_end_matches(PACKED) == FIRST) {
            return Err(io::Error::new(io::ErrorKind::NotFound, format!("there is no page in {}", from.display())));
        }
        Ok(Self::of(files, may))
    }

    /// Hands out a file, or the page itself for an empty name.
    pub async fn offer(&self, name: &str, asks: &HeaderMap) -> Response {
        let name = if name.is_empty() { FIRST } else { name };
        let Some(File { content, is_packed, tag }) = self.files.get(name) else {
            return StatusCode::NOT_FOUND.into_response();
        };
        let mut response = if knows(asks, tag) {
            StatusCode::NOT_MODIFIED.into_response()
        } else if *is_packed && !unpacks(asks) {
            // Only something between the browser and the hub asks for this.
            let content = content.clone();
            match tokio::task::spawn_blocking(move || unpack(&content)).await {
                Ok(Ok(content)) => Body::from(content).into_response(),
                _ => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
            }
        } else {
            let mut response = Body::from(content.clone()).into_response();
            if *is_packed {
                response.headers_mut().insert(header::CONTENT_ENCODING, HeaderValue::from_static("br"));
            }
            response
        };
        let says = [
            (header::CONTENT_TYPE, kind(name)),
            // Asks each time whether there is a newer one, and takes the one it has if not.
            (header::CACHE_CONTROL, "no-cache"),
            (header::VARY, "accept-encoding"),
            (header::REFERRER_POLICY, "no-referrer"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (HeaderName::from_static("cross-origin-opener-policy"), "same-origin"),
            (HeaderName::from_static("cross-origin-resource-policy"), "same-origin"),
            (HeaderName::from_static("x-robots-tag"), "noindex"),
        ];
        let headers = response.headers_mut();
        headers.extend(says.map(|(name, value)| (name, HeaderValue::from_static(value))));
        headers.insert(header::CONTENT_SECURITY_POLICY, self.may.clone());
        // Weak, because it is the same for both ways to send a file.
        if let Ok(tag) = HeaderValue::from_str(&format!("W/\"{tag}\"")) {
            headers.insert(header::ETAG, tag);
        }
        response
    }
}

/// Puts the files of a folder into one, and makes them as small as they get. That takes a while.
pub fn pack(folder: &Path, into: &Path) -> io::Result<()> {
    let mut package = tar::Builder::new(io::BufWriter::new(fs::File::create(into)?));
    for (name, content) in in_folder(folder)? {
        let packed = small(&content)?;
        let (name, content) =
            if packed.len() < content.len() { (name + PACKED, packed.into()) } else { (name, content) };
        let mut header = tar::Header::new_gnu();
        header.set_size(content.len() as u64);
        header.set_mode(0o644);
        package.append_data(&mut header, name, &content[..])?;
    }
    package.into_inner()?.into_inner()?.sync_all()
}

/// All files of a folder and of those in it, with `/` in their names, in the same order everywhere.
fn in_folder(folder: &Path) -> io::Result<Vec<(String, Bytes)>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(folder)? {
        let (path, name) = {
            let entry = entry?;
            (entry.path(), entry.file_name().to_string_lossy().into_owned())
        };
        if path.is_dir() {
            files.extend(in_folder(&path)?.into_iter().map(|(inside, content)| (format!("{name}/{inside}"), content)));
        } else {
            files.push((name, fs::read(&path)?.into()));
        }
    }
    files.sort_by(|(a, _), (b, _)| a.cmp(b));
    Ok(files)
}

fn in_package(file: &Path) -> io::Result<Vec<(String, Bytes)>> {
    let mut package = tar::Archive::new(io::BufReader::new(fs::File::open(file)?));
    let entries = package.entries()?.map(|entry| {
        let mut entry = entry?;
        let name = entry.path()?.to_string_lossy().replace('\\', "/");
        let mut content = Vec::new();
        entry.read_to_end(&mut content)?;
        Ok((name, content.into()))
    });
    entries.collect()
}

fn small(content: &[u8]) -> io::Result<Vec<u8>> {
    let mut packed = brotli::CompressorWriter::new(Vec::new(), 1 << 16, 11, 24);
    packed.write_all(content)?;
    packed.flush()?;
    Ok(packed.into_inner())
}

fn unpack(content: &[u8]) -> io::Result<Vec<u8>> {
    let mut unpacked = Vec::new();
    brotli::Decompressor::new(content, 1 << 16).take(LARGEST).read_to_end(&mut unpacked)?;
    Ok(unpacked)
}

/// Whether the browser has this very file already. Something on the way may have added that a tag is weak, or not.
fn knows(asks: &HeaderMap, tag: &str) -> bool {
    let known = asks.get_all(header::IF_NONE_MATCH).iter().filter_map(|known| known.to_str().ok());
    known.flat_map(|known| known.split(',')).any(|known| known.trim().trim_start_matches("W/").trim_matches('"') == tag)
}

fn unpacks(asks: &HeaderMap) -> bool {
    let ways = asks.get_all(header::ACCEPT_ENCODING).iter().filter_map(|ways| ways.to_str().ok());
    ways.flat_map(|ways| ways.split(',')).any(|way| match way.trim().split_once(';') {
        Some((name, how)) => name.trim() == "br" && how.trim() != "q=0",
        None => way.trim() == "br",
    })
}

fn kind(name: &str) -> &'static str {
    match name.rsplit_once('.').map(|(_, ending)| ending) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("avif") => "image/avif",
        Some("wasm") => "application/wasm",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use http_body_util::BodyExt;

    use super::*;

    fn asks(headers: &[(HeaderName, &'static str)]) -> HeaderMap {
        headers.iter().map(|(name, value)| (name.clone(), HeaderValue::from_static(value))).collect()
    }

    async fn content(response: Response) -> Bytes {
        response.into_body().collect().await.unwrap().to_bytes()
    }

    #[tokio::test]
    async fn a_page_comes_out_of_its_package_as_it_went_in() {
        let place = tempfile::tempdir().unwrap();
        let (folder, file) = (place.path().join("page"), place.path().join("page.tar"));
        fs::create_dir_all(folder.join("parts")).unwrap();
        let program = "let me = 'the same again and again';\n".repeat(1000);
        fs::write(folder.join(FIRST), "<p>").unwrap();
        fs::write(folder.join("parts/app.js"), &program).unwrap();
        pack(&folder, &file).unwrap();
        assert!(fs::metadata(&file).unwrap().len() < 10_000);

        for from in [&file, &folder] {
            let pages = Pages::read(from, "default-src 'self'").unwrap();
            let first = pages.offer("", &asks(&[])).await;
            assert_eq!(first.headers()[header::CONTENT_SECURITY_POLICY], "default-src 'self'");
            assert_eq!(
                (&first.headers()[header::CONTENT_TYPE], first.status()),
                (&kind(FIRST).parse().unwrap(), StatusCode::OK)
            );
            assert_eq!(content(first).await, "<p>");
            // Also for whoever can't unpack it.
            let plain = pages.offer("parts/app.js", &asks(&[(header::ACCEPT_ENCODING, "gzip, br;q=0")])).await;
            assert!(!plain.headers().contains_key(header::CONTENT_ENCODING));
            assert_eq!(content(plain).await, program);
        }

        let pages = Pages::read(&file, "").unwrap();
        let small = pages.offer("parts/app.js", &asks(&[(header::ACCEPT_ENCODING, "gzip, br")])).await;
        assert_eq!(small.headers()[header::CONTENT_ENCODING], "br");
        let tag = small.headers()[header::ETAG].clone();
        assert_eq!(unpack(&content(small).await).unwrap(), program.as_bytes());
        let mut again = asks(&[(header::ACCEPT_ENCODING, "gzip, br")]);
        again.insert(header::IF_NONE_MATCH, tag);
        assert_eq!(pages.offer("parts/app.js", &again).await.status(), StatusCode::NOT_MODIFIED);
        assert_eq!(pages.offer("", &again).await.status(), StatusCode::OK);
        assert_eq!(pages.offer("../page.tar", &asks(&[])).await.status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn a_folder_without_a_page_is_refused() {
        let place = tempfile::tempdir().unwrap();
        fs::write(place.path().join("something.js"), "").unwrap();
        assert!(Pages::read(place.path(), "").is_err());
        assert!(Pages::read(&place.path().join("missing"), "").is_err());
    }
}
