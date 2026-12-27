//! What the two say to each other.

use hub_protocol::Bytes;
use iroh::endpoint::{RecvStream, SendStream};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use zeroize::Zeroizing;

use crate::{ApprovalError, Result};

/// What the app says first.
#[derive(Serialize, Deserialize)]
pub struct Hello {
    pub proof: Bytes,
    /// Of the random number that the digits follow from. That comes only after the new device has said what it is.
    pub promise: Bytes,
}

/// Much more than anybody needs here.
const MOST: usize = 256 * 1024;

/// Bytes in both directions.
pub struct Line(pub SendStream, pub RecvStream);

impl Line {
    pub async fn say(&mut self, what: &impl Serialize) -> Result<()> {
        let text = Zeroizing::new(serde_json::to_vec(what).map_err(ApprovalError::setup)?);
        let length = u32::try_from(text.len()).map_err(ApprovalError::setup)?;
        self.0.write_all(&length.to_be_bytes()).await.map_err(gone)?;
        self.0.write_all(&text).await.map_err(gone)
    }

    pub async fn hear<T: DeserializeOwned>(&mut self) -> Result<T> {
        let mut length = [0; 4];
        self.1.read_exact(&mut length).await.map_err(gone)?;
        let length = u32::from_be_bytes(length) as usize;
        if length > MOST {
            return Err(ApprovalError::Gone);
        }
        let mut text = Zeroizing::new(vec![0; length]);
        self.1.read_exact(&mut text).await.map_err(gone)?;
        serde_json::from_slice(&text).map_err(gone)
    }
}

fn gone(error: impl std::fmt::Display) -> ApprovalError {
    tracing::debug!(%error, "the other device does not go on");
    ApprovalError::Gone
}
