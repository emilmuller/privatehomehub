//! Requests to a hub over any stream of bytes.
//!
//! Apps speak to their hub with reqwest. In a browser that can only fetch what the browser itself gets to, and that would
//! end the encryption at whatever stands in front of the hub. So a page has a way of its own to the hub (`hub-web-way`),
//! and needs something that speaks HTTP over it. This does, and calls everything as reqwest does, so that `hub-client` is
//! the same in both places.
//!
//! It speaks HTTP/1.1. Streams cost next to nothing there, so each request gets one of its own.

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
