use std::{collections::HashMap, fmt::Write};

use axum::{
    http::{HeaderName, HeaderValue, Method, StatusCode, header, request::Parts},
    response::{IntoResponse, Response},
};
use bytes::{Bytes, BytesMut};

use crate::{File, Kept, Thaw, Upload, escaped, give, xml};

const CLASS: HeaderName = HeaderName::from_static("x-amz-storage-class");
const TAG: &str = "\"tag\"";
/// How many names a list has, so that longer ones come in parts.
const PAGE: usize = 100;

pub fn answer(kept: &mut Kept, parts: &Parts, name: &str, query: &HashMap<String, String>, body: Bytes) -> Response {
    let class = parts.headers.get(CLASS).and_then(|class| class.to_str().ok()).map(str::to_owned);
    let number = || query.get("partNumber").and_then(|number| number.parse().ok());
    match (&parts.method, query.get("uploadId")) {
        (&Method::GET, _) if query.contains_key("list-type") => list(kept, name, query),
        (&Method::POST, _) if query.contains_key("uploads") => {
            let id = format!("upload-{}", kept.received.len());
            kept.uploads.insert(id.clone(), Upload { class, ..Upload::default() });
            xml(
                StatusCode::OK,
                format!("<InitiateMultipartUploadResult><UploadId>{id}</UploadId></InitiateMultipartUploadResult>"),
            )
        }
        (&Method::PUT, Some(id)) => match (kept.uploads.get_mut(id), number()) {
            (Some(upload), Some(number)) => {
                upload.pieces.insert(number, body);
                [(header::ETAG, TAG)].into_response()
            }
            _ => failure(StatusCode::NOT_FOUND, "NoSuchUpload"),
        },
        (&Method::POST, Some(id)) => {
            let Some(upload) = kept.uploads.remove(id) else { return failure(StatusCode::NOT_FOUND, "NoSuchUpload") };
            let content = upload.pieces.into_values().fold(BytesMut::new(), |mut all, piece| {
                all.extend_from_slice(&piece);
                all
            });
            kept.files.insert(name.to_owned(), File::new(content.freeze(), upload.class));
            let result = format!("<Key>{}</Key><ETag>{TAG}</ETag>", escaped(name));
            xml(StatusCode::OK, format!("<CompleteMultipartUploadResult>{result}</CompleteMultipartUploadResult>"))
        }
        (&Method::DELETE, Some(id)) => {
            kept.uploads.remove(id);
            StatusCode::NO_CONTENT.into_response()
        }
        (&Method::PUT, None) => {
            kept.files.insert(name.to_owned(), File::new(body, class));
            [(header::ETAG, TAG)].into_response()
        }
        (&Method::DELETE, None) => {
            kept.files.remove(name);
            StatusCode::NO_CONTENT.into_response()
        }
        _ => match kept.files.get_mut(name) {
            Some(file) => about(file, parts, query),
            None => failure(StatusCode::NOT_FOUND, "NoSuchKey"),
        },
    }
}

fn about(file: &mut File, parts: &Parts, query: &HashMap<String, String>) -> Response {
    match parts.method {
        Method::POST if query.contains_key("restore") => {
            if file.is_frozen() && file.thaw == Thaw::None {
                file.thaw = Thaw::Ordered;
            }
            StatusCode::ACCEPTED.into_response()
        }
        Method::GET if file.is_frozen() => failure(StatusCode::FORBIDDEN, "InvalidObjectState"),
        Method::GET => give(&file.content, &parts.headers),
        Method::HEAD => {
            let mut answer = file.content.clone().into_response();
            if let Some(class) = file.class.as_deref().and_then(|class| class.parse().ok()) {
                answer.headers_mut().insert(CLASS, class);
            }
            let state = match file.thaw {
                Thaw::None => None,
                // It is over by the next time somebody asks.
                Thaw::Ordered => Some(r#"ongoing-request="true""#),
                Thaw::Ready => Some(r#"ongoing-request="false", expiry-date="Fri, 21 Dec 2040 00:00:00 GMT""#),
            };
            if let Some(state) = state {
                answer.headers_mut().insert("x-amz-restore", HeaderValue::from_static(state));
                file.thaw = Thaw::Ready;
            }
            answer
        }
        _ => failure(StatusCode::METHOD_NOT_ALLOWED, "MethodNotAllowed"),
    }
}

fn list(kept: &Kept, bucket: &str, query: &HashMap<String, String>) -> Response {
    let bucket = format!("{}/", bucket.trim_end_matches('/'));
    let folder = format!("{bucket}{}", query.get("prefix").map_or("", |prefix| prefix));
    let after = query.get("continuation-token").map(|name| format!("{bucket}{name}"));
    let mut names = kept.files.iter().filter(|(name, _)| {
        name.starts_with(&folder) && after.as_ref().is_none_or(|after| name.as_str() > after.as_str())
    });
    let mut out = String::from("<ListBucketResult>");
    let mut last = None;
    for (name, file) in names.by_ref().take(PAGE) {
        let name = escaped(&name[bucket.len()..]);
        let size = file.content.len();
        let _ = write!(
            out,
            "<Contents><Key>{name}</Key><Size>{size}</Size><ETag>{TAG}</ETag>\
             <LastModified>2026-01-01T00:00:00.000Z</LastModified></Contents>"
        );
        last = Some(name);
    }
    let more = names.next().is_some();
    if let Some(last) = last.filter(|_| more) {
        let _ = write!(out, "<NextContinuationToken>{last}</NextContinuationToken>");
    }
    let _ = write!(out, "<IsTruncated>{more}</IsTruncated></ListBucketResult>");
    xml(StatusCode::OK, out)
}

fn failure(status: StatusCode, code: &str) -> Response {
    xml(status, format!("<Error><Code>{code}</Code><Message>{code}</Message></Error>"))
}
