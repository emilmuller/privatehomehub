//! What a page says first.

use std::io;

use hub_crypto::away::{AwayKey, is_answer};
use rustls::ConnectionCommon;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::{Result, WayError};

/// Who is at the other end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    /// Somebody who wants to sign in. The hub knows nothing about them.
    SignsIn,
    /// The device that goes by this name, see `hub_crypto::away`.
    Device([u8; 32]),
}

const SIGNS_IN: u8 = 0;
const DEVICE: u8 = 1;

const WELCOME: u8 = 0;
const NOT_KNOWN: u8 = 1;

/// Something that only the two ends of this connection know. Whoever signs it is at the other end now.
pub(crate) fn question<Side>(connection: &ConnectionCommon<Side>) -> io::Result<[u8; 32]> {
    connection.export_keying_material([0; 32], b"private home hub web way v1", None).map_err(io::Error::other)
}

pub(crate) async fn greet(
    stream: &mut (impl AsyncRead + AsyncWrite + Unpin),
    question: &[u8; 32],
    device: Option<&AwayKey>,
) -> Result<()> {
    let greeting = match device {
        Some(key) => [&[DEVICE][..], &key.name(), &key.answer(question)].concat(),
        None => vec![SIGNS_IN],
    };
    stream.write_all(&greeting).await?;
    stream.flush().await?;
    match stream.read_u8().await? {
        WELCOME => Ok(()),
        _ => Err(WayError::TurnedAway),
    }
}

/// `may_come` decides who is let in.
pub(crate) async fn hear_greeting(
    stream: &mut (impl AsyncRead + AsyncWrite + Unpin),
    question: &[u8; 32],
    may_come: impl AsyncFnOnce(Who) -> bool,
) -> Result<Who> {
    let who = match stream.read_u8().await? {
        SIGNS_IN => Some(Who::SignsIn),
        DEVICE => {
            let (mut name, mut answer) = ([0; 32], [0; 64]);
            stream.read_exact(&mut name).await?;
            stream.read_exact(&mut answer).await?;
            is_answer(&name, question, &answer).then_some(Who::Device(name))
        }
        _ => None,
    };
    let who = match who {
        Some(who) if may_come(who).await => Some(who),
        _ => None,
    };
    stream.write_u8(if who.is_some() { WELCOME } else { NOT_KNOWN }).await?;
    stream.flush().await?;
    who.ok_or(WayError::TurnedAway)
}
