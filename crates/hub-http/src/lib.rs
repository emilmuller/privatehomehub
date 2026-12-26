//! Requests to a hub over any stream of bytes.
//!
//! Apps speak to their hub with reqwest. In a browser that can only fetch what the browser itself gets to, and a hub at
//! home has no name and no certificate that a browser knows. So a page opens its own streams to the hub, with our own TLS
//! inside, and needs something that speaks HTTP over them. This does, and calls everything as reqwest does, so that
//! `hub-client` is the same in both places.
//!
//! It speaks HTTP/1.1. Streams cost next to nothing here, so each of them carries one request at a time, and is kept for
//! the next one.

mod error;
mod line;
mod request;
mod response;

pub use error::Error;
pub use http::{Method, StatusCode, header};
pub use line::{Client, Dial, Stream};
pub use request::{Body, Request, RequestBuilder};
pub use response::Response;
pub use url::Url;

pub type Result<T, E = Error> = std::result::Result<T, E>;
