//! A Home Assistant Green only starts from a USB stick if its own system asks it to. Home Assistant OS lets somebody in to
//! do that if their key was on the stick when it started, see `image/from-home-assistant` in the repository for the rest.
//! <https://developers.home-assistant.io/docs/operating-system/debugging>

use std::sync::Arc;

use hub_protocol::prepared::seed;
use russh::{
    Disconnect,
    keys::{PrivateKey, PrivateKeyWithHashAlg, ssh_key::private::Ed25519Keypair},
};

use crate::{
    Error, Result,
    ssh::{connect, hear},
};

/// What a computer with Home Assistant OS is called unless somebody gave it another name, and where it lets people in.
const GREEN: (&str, u16) = ("homeassistant.local", 22222);
/// The stick has the script for it, which says itself why it can't.
const START: &str = "mkdir -p /tmp/homehub-stick && cd /tmp && \
    { mountpoint -q homehub-stick || mount -o ro /dev/disk/by-partlabel/START homehub-stick; } && \
    sh homehub-stick/from-home-assistant/start-from-stick";
/// What it says at last.
const STARTS: &str = "starts from the stick now";

fn key(secret: &str) -> PrivateKey {
    let mut key = PrivateKey::from(Ed25519Keypair::from_seed(&seed(secret)));
    key.set_comment("private-home-hub");
    key
}

/// The file on the stick that lets this app in.
pub(crate) fn lets_in(secret: &str) -> String {
    let line = key(secret).public_key().to_openssh().unwrap_or_default();
    format!("{line}\n")
}

/// Starts the Green from the stick that this app has prepared, once. [`Error::Unreachable`] and [`Error::WrongPassword`]
/// until it has been restarted with the stick in it.
pub async fn start_from_stick(secret: &str) -> Result<()> {
    start(GREEN, secret).await
}

async fn start((host, port): (&str, u16), secret: &str) -> Result<()> {
    let mut session = connect(host, port).await?;
    let key = PrivateKeyWithHashAlg::new(Arc::new(key(secret)), None);
    if !session.authenticate_publickey("root", key).await?.success() {
        return Err(Error::WrongPassword);
    }
    let mut channel = session.channel_open_session().await?;
    channel.exec(true, START).await?;
    let heard = hear(&mut channel).await;
    // It restarts at the end, so nobody may be there any more to say goodbye.
    let _ = session.disconnect(Disconnect::ByApplication, "", "").await;
    match heard.said.contains(STARTS) {
        true => Ok(()),
        false => heard.result().map(drop).and(Err(Error::NotSuited("the stick can't start this computer".into()))),
    }
}
