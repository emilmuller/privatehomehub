//! What two hubs say first. iroh knows the other end by a key that quantum computers could forge one day, and that is
//! not the one people have an invitation from. So each proves that it holds the key of its hub, for this very connection:
//! what they sign follows from the secret that only the two ends of the connection have.

use std::time::Duration;

use hub_protocol::{Bytes, HubKey};
use hub_tls::{HubIdentity, Proof};
use iroh::endpoint::{Connection, RecvStream, SendStream};
use noq_proto::crypto::rustls::HandshakeData;
use rustls::NamedGroup;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use uuid::Uuid;

use crate::{BridgeError, Result, Welcome};

/// Long enough for the other side of the world through a relay.
const PATIENCE: Duration = Duration::from_secs(15);
const LARGEST: usize = 16 * 1024;

/// Another number each time a hub starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run(Uuid);

impl Run {
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

#[derive(Serialize, Deserialize)]
struct Hello {
    key: Bytes,
    signature: Bytes,
    run: Run,
}

#[derive(Serialize, Deserialize)]
struct Answer {
    hello: Hello,
    welcome: Welcome,
}

#[derive(Clone, Copy)]
enum Side {
    Calls,
    Answers,
}

/// Ways to agree on a key that quantum computers cannot follow. This version only offers the first one. The others are here
/// for a newer one that prefers them.
const SEALED_WELL: [NamedGroup; 3] =
    [NamedGroup::X25519MLKEM768, NamedGroup::secp256r1MLKEM768, NamedGroup::secp384r1MLKEM1024];

fn words(connection: &Connection, side: Side) -> Result<Vec<u8>> {
    let is_sealed_well = connection
        .handshake_data()
        .and_then(|data| data.downcast::<HandshakeData>().ok())
        .and_then(|data| data.negotiated_key_exchange_group)
        .is_some_and(|group| SEALED_WELL.contains(&group));
    if !is_sealed_well {
        return Err(BridgeError::Hello("the connection is not safe from quantum computers"));
    }
    let mut shared = [0; 32];
    connection
        .export_keying_material(&mut shared, b"EXPORTER-homehub-bridge", b"")
        .map_err(|_| BridgeError::Hello("the connection has no secret"))?;
    let side = match side {
        Side::Calls => "calls",
        Side::Answers => "answers",
    };
    Ok([b"Private Home Hub, from home to home, version 1: ", side.as_bytes(), &shared].concat())
}

fn hello(connection: &Connection, identity: &HubIdentity, run: Run, side: Side) -> Result<Hello> {
    let proof = identity.prove(&words(connection, side)?).map_err(|_| BridgeError::Hello("this hub cannot sign"))?;
    Ok(Hello { key: proof.key.into(), signature: proof.signature.into(), run })
}

fn who(connection: &Connection, hello: Hello, side: Side) -> Result<(HubKey, Run)> {
    let proof = Proof { key: hello.key.0, signature: hello.signature.0 };
    let key = proof.of(&words(connection, side)?);
    Ok((key.ok_or(BridgeError::Hello("the other hub could not prove who it is"))?, hello.run))
}

async fn write(stream: &mut SendStream, message: &impl Serialize) -> Result<()> {
    let message = serde_json::to_vec(message).expect("plain data");
    stream.write_all(&message).await.map_err(BridgeError::lost)?;
    stream.finish().map_err(BridgeError::lost)
}

async fn read<T: DeserializeOwned>(stream: &mut RecvStream) -> Result<T> {
    let message = stream.read_to_end(LARGEST).await.map_err(BridgeError::lost)?;
    serde_json::from_slice(&message).map_err(|_| BridgeError::OtherVersion)
}

/// The hub that called finds out whether it reached `expected`, and how welcome it is there.
pub async fn call(
    connection: &Connection,
    identity: &HubIdentity,
    run: Run,
    expected: HubKey,
) -> Result<(Run, Welcome)> {
    let talk = async {
        let (mut send, mut receive) = connection.open_bi().await.map_err(BridgeError::lost)?;
        write(&mut send, &hello(connection, identity, run, Side::Calls)?).await?;
        let answer: Answer = read(&mut receive).await?;
        let (hub, theirs) = who(connection, answer.hello, Side::Answers)?;
        if hub != expected {
            return Err(BridgeError::Hello("this is another hub than expected"));
        }
        Ok((theirs, answer.welcome))
    };
    tokio::time::timeout(PATIENCE, talk).await.map_err(BridgeError::lost)?
}

/// The hub that was called finds out who it is. `welcome` decides what to say to them.
pub async fn answer(
    connection: &Connection,
    identity: &HubIdentity,
    run: Run,
    welcome: impl AsyncFnOnce(HubKey) -> Welcome,
) -> Result<(HubKey, Run, Welcome)> {
    let talk = async {
        let (mut send, mut receive) = connection.accept_bi().await.map_err(BridgeError::lost)?;
        let (caller, theirs) = who(connection, read(&mut receive).await?, Side::Calls)?;
        let welcome = welcome(caller).await;
        write(&mut send, &Answer { hello: hello(connection, identity, run, Side::Answers)?, welcome }).await?;
        // Otherwise the answer could get lost when the connection is closed right after it.
        _ = send.stopped().await;
        Ok((caller, theirs, welcome))
    };
    tokio::time::timeout(PATIENCE, talk).await.map_err(BridgeError::lost)?
}
