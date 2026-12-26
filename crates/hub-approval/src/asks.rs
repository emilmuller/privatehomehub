//! The new device's side.

use hub_crypto::secret::new_code;
use hub_protocol::{Bytes, NewDevice};
use hub_reach::Reach;
use hub_tasks::timeout;
use iroh::{
    Endpoint,
    endpoint::{Connection, VarInt},
};

use crate::{
    Allowed, ApprovalError, PATIENCE, PROTOCOL, Result,
    code::{Key, digits, promise},
    says::{Hello, Line},
    transport,
};

/// A device that shows a code.
pub struct Waiting {
    code: String,
    key: Key,
    endpoint: Endpoint,
}

impl Waiting {
    /// Makes a code that somebody can type from now on.
    pub async fn start(reach: &Reach) -> Result<Self> {
        let code = new_code();
        let key = Key::of(&code);
        let endpoint =
            hub_reach::bind(&key.endpoint, reach, PROTOCOL, transport()).await.map_err(ApprovalError::setup)?;
        if let Reach::Internet { .. } = reach {
            timeout(PATIENCE, endpoint.online()).await.map_err(|_| ApprovalError::Offline)?;
        }
        Ok(Self { code, key, endpoint })
    }

    pub fn code(&self) -> &str {
        &self.code
    }

    /// Waits for whoever types the code, and says which device this is.
    pub async fn asked(self, device: &NewDevice) -> Result<Asked> {
        let (connection, line, promised) = loop {
            let incoming = self.endpoint.accept().await.ok_or(ApprovalError::Gone)?;
            match timeout(PATIENCE, async { self.greet(incoming.await.ok()?).await }).await {
                Ok(Some(met)) => break met,
                _ => tracing::debug!("somebody came who does not know the code"),
            }
        };
        // There is one try from here on. Whoever could go back after they have heard what this device says, could make
        // another promise, one that leads to the digits they want.
        let met = timeout(PATIENCE, meet(line, device, &promised)).await.map_err(|_| ApprovalError::Gone)?;
        let (line, digits) = met?;
        Ok(Asked { digits, line, connection, _endpoint: self.endpoint })
    }

    /// Lets in somebody who knows the code, with what they promise.
    async fn greet(&self, connection: Connection) -> Option<(Connection, Line, Bytes)> {
        let (send, receive) = connection.accept_bi().await.ok()?;
        let mut line = Line(send, receive);
        let hello: Hello = line.hear().await.ok()?;
        if same(&hello.proof.0, &self.key.proof(&connection).ok()?) {
            return Some((connection, line, hello.promise));
        }
        connection.close(VarInt::from_u32(1), b"wrong code");
        None
    }
}

async fn meet(mut line: Line, device: &NewDevice, promised: &Bytes) -> Result<(Line, String)> {
    line.say(device).await?;
    let nonce: Bytes = line.hear().await?;
    let nonce = nonce.0.try_into().map_err(|_| ApprovalError::Gone)?;
    if promise(&nonce)[..] != promised.0[..] {
        return Err(ApprovalError::Gone);
    }
    let digits = digits(&nonce, &device.public_key.0);
    Ok((line, digits))
}

/// Somebody has typed the code, and decides now.
pub struct Asked {
    digits: String,
    line: Line,
    connection: Connection,
    _endpoint: Endpoint,
}

impl Asked {
    /// Two digits that the other device shows too.
    pub fn digits(&self) -> &str {
        &self.digits
    }

    /// Nothing if they do not want it.
    pub async fn answer(mut self) -> Result<Option<Allowed>> {
        let answer = self.line.hear().await;
        self.connection.close(VarInt::from_u32(0), b"thanks");
        answer
    }
}

/// Takes as long for any two of the same length.
fn same(one: &[u8], other: &[u8]) -> bool {
    one.len() == other.len() && one.iter().zip(other).fold(0, |all, (a, b)| all | (a ^ b)) == 0
}
