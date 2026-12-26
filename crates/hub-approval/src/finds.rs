//! The side of the device where somebody is signed in.

use hub_crypto::secret::random_bytes;
use hub_protocol::{Bytes, NewDevice};
use hub_reach::Reach;
use hub_tasks::timeout;
use iroh::{Endpoint, endpoint::Connection};

use crate::{
    Allowed, ApprovalError, PATIENCE, PROTOCOL, Result,
    code::{Key, digits, promise},
    says::{Hello, Line},
    transport,
};

/// A device that wants to be let in.
pub struct Request {
    device: NewDevice,
    digits: String,
    line: Line,
    connection: Connection,
    _endpoint: Endpoint,
}

impl Request {
    /// Finds the device that shows this code. `reach` has to lead to where it waits.
    pub async fn find(code: &str, reach: &Reach) -> Result<Self> {
        let key = Key::of(code);
        let endpoint =
            hub_reach::bind(&random_bytes(), reach, PROTOCOL, transport()).await.map_err(ApprovalError::setup)?;
        let there = hub_reach::address(&reach.place_of(key.name())).ok_or(ApprovalError::WrongCode)?;
        let connecting = timeout(PATIENCE, endpoint.connect(there, PROTOCOL));
        let Ok(Ok(connection)) = connecting.await else { return Err(ApprovalError::WrongCode) };
        let (device, digits, line) =
            timeout(PATIENCE, meet(&key, &connection)).await.map_err(|_| ApprovalError::Gone)??;
        Ok(Self { device, digits, line, connection, _endpoint: endpoint })
    }

    pub fn device(&self) -> &NewDevice {
        &self.device
    }

    /// Two digits that the other device shows too. If it does not, somebody is in between.
    pub fn digits(&self) -> &str {
        &self.digits
    }

    pub async fn allow(self, allowed: &Allowed) -> Result<()> {
        self.say(Some(allowed)).await
    }

    pub async fn deny(self) -> Result<()> {
        self.say(None).await
    }

    async fn say(mut self, answer: Option<&Allowed>) -> Result<()> {
        self.line.say(&answer).await?;
        // The other end says goodbye once it has heard that.
        timeout(PATIENCE, self.connection.closed()).await.map_err(|_| ApprovalError::Gone)?;
        Ok(())
    }
}

async fn meet(key: &Key, connection: &Connection) -> Result<(NewDevice, String, Line)> {
    let (send, receive) = connection.open_bi().await.map_err(|_| ApprovalError::Gone)?;
    let mut line = Line(send, receive);
    let nonce = random_bytes();
    let hello = Hello { proof: key.proof(connection)?.to_vec().into(), promise: promise(&nonce).to_vec().into() };
    line.say(&hello).await?;
    let device: NewDevice = line.hear().await?;
    line.say(&Bytes(nonce.to_vec())).await?;
    let digits = digits(&nonce, &device.public_key.0);
    Ok((device, digits, line))
}
