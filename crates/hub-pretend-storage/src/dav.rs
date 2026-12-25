use std::{collections::BTreeSet, fmt::Write};

use axum::{
    http::{Method, StatusCode, request::Parts},
    response::{IntoResponse, Response},
};
use bytes::Bytes;

use crate::{File, Kept, decoded, escaped, give, xml};

/// Folders are only there while something is in them, or while they are being made.
pub fn answer(kept: &mut Kept, parts: &Parts, name: &str, body: Bytes) -> Response {
    let name = name.trim_end_matches('/');
    match parts.method.as_str() {
        "PUT" => {
            kept.files.insert(name.to_owned(), File::new(body, None));
            StatusCode::CREATED.into_response()
        }
        "DELETE" => match kept.files.remove(name) {
            Some(_) => StatusCode::NO_CONTENT.into_response(),
            None => StatusCode::NOT_FOUND.into_response(),
        },
        "MKCOL" => StatusCode::CREATED.into_response(),
        "MOVE" => {
            let to = parts.headers.get("destination").and_then(|to| to.to_str().ok());
            let to = to.and_then(|to| Some(decoded(to.split_once("://")?.1.split_once('/')?.1)));
            match (kept.files.remove(name), to) {
                (Some(file), Some(to)) => {
                    kept.files.insert(to, file);
                    StatusCode::CREATED.into_response()
                }
                _ => StatusCode::NOT_FOUND.into_response(),
            }
        }
        "PROPFIND" => match parts.headers.get("depth").map(|depth| depth.as_bytes()) {
            Some(b"0") => describe(kept, name, false),
            Some(b"1") => describe(kept, name, true),
            // As Apache does it.
            _ => StatusCode::FORBIDDEN.into_response(),
        },
        _ if parts.method == Method::GET => match kept.files.get(name) {
            Some(file) => give(&file.content, &parts.headers),
            None => StatusCode::NOT_FOUND.into_response(),
        },
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

fn describe(kept: &Kept, name: &str, with_content: bool) -> Response {
    let mut out = String::from("<D:multistatus xmlns:D=\"DAV:\">");
    if let Some(file) = kept.files.get(name) {
        entry(&mut out, name, Some(file.content.len()));
    } else {
        let folder = format!("{name}/");
        let inside: Vec<_> = kept.files.iter().filter(|(name, _)| name.starts_with(&folder)).collect();
        if inside.is_empty() && name.contains('/') {
            return StatusCode::NOT_FOUND.into_response();
        }
        entry(&mut out, name, None);
        if with_content {
            let mut folders = BTreeSet::new();
            for (name, file) in inside {
                match name[folder.len()..].find('/') {
                    Some(end) => _ = folders.insert(&name[..folder.len() + end]),
                    None => entry(&mut out, name, Some(file.content.len())),
                }
            }
            for folder in folders {
                entry(&mut out, folder, None);
            }
        }
    }
    out.push_str("</D:multistatus>");
    xml(StatusCode::MULTI_STATUS, out)
}

/// A folder has no size.
fn entry(out: &mut String, name: &str, size: Option<usize>) {
    let (end, kind) = match size {
        Some(size) => ("", format!("<D:getcontentlength>{size}</D:getcontentlength><D:resourcetype/>")),
        None => ("/", "<D:resourcetype><D:collection/></D:resourcetype>".into()),
    };
    let _ = write!(
        out,
        "<D:response><D:href>/{}{end}</D:href><D:propstat><D:prop>\
         <D:getlastmodified>Thu, 01 Jan 2026 00:00:00 GMT</D:getlastmodified>{kind}</D:prop>\
         <D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>",
        escaped(name).replace(' ', "%20")
    );
}
