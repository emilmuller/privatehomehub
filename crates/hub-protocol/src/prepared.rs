//! A hub that an app prepares before its computer has ever been on, such as on a memory card.
//!
//! The app makes a secret, keeps it, and writes it into the file [`SECRET`] on the card. Once the hub runs, it shows with
//! its [`proof`] that it has the same secret, for the key that it has made for itself. So the app can tell it from every
//! other hub on the network, and a program that only pretends to be it never gets the secret. From then on, the secret is
//! the one of the link that sets up the hub, as if somebody had copied that link from the hub's own computer.

use data_encoding::BASE64URL_NOPAD;
use serde::{Deserialize, Serialize};

use crate::HubKey;

/// Says what a card is for. It lies where the app puts [`SECRET`].
pub const CARD: &str = "card.json";
/// The app puts the secret here.
pub const SECRET: &str = "owner.txt";
/// The app puts this empty file there if the card is only to bring the hub to the computer's own storage, which deletes
/// what was there. Without it, the hub runs from the card.
pub const OWN_STORAGE: &str = "own-storage.txt";
/// What Home Assistant OS reads when it starts while the stick is in the same computer: whoever has one of these keys may
/// sign in. The app puts its own there, see [`seed`].
pub const LETS_IN: &str = "authorized_keys";
/// The first start makes this file, so from then on the card can't make another hub.
pub const INSTALLED: &str = "installed.txt";

/// What [`CARD`] says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    /// The computer that starts from it, such as `green`.
    pub board: String,
}

/// What a hub that was prepared with `secret` says about itself. This tells nobody the secret, because that one is random
/// and has 256 bits, see [`is_secret`].
pub fn proof(secret: &str, hub: &HubKey) -> String {
    let key = blake3::derive_key("private-home-hub 2027 proof of a prepared hub", secret.as_bytes());
    BASE64URL_NOPAD.encode(blake3::keyed_hash(&key, &hub.0).as_bytes())
}

/// What the key is made of that the app shows to Home Assistant OS, to have it start the computer from the stick. It comes
/// from the same secret, so that an app that was closed meanwhile still has it.
pub fn seed(secret: &str) -> [u8; 32] {
    blake3::derive_key("private-home-hub 2027 key for the system before a prepared hub", secret.as_bytes())
}

/// Whether this can be such a secret. Something that a person made up could be guessed from the [`proof`].
pub fn is_secret(text: &str) -> bool {
    BASE64URL_NOPAD.decode(text.as_bytes()).is_ok_and(|bytes| bytes.len() == 32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_proof_belongs_to_one_secret_and_one_hub() {
        let [secret, other] = [7, 8].map(|byte| BASE64URL_NOPAD.encode(&[byte; 32]));
        let proof = proof(&secret, &HubKey([1; 32]));
        assert_eq!(proof, super::proof(&secret, &HubKey([1; 32])));
        assert_ne!(proof, super::proof(&secret, &HubKey([2; 32])));
        assert_ne!(proof, super::proof(&other, &HubKey([1; 32])));
        assert!(is_secret(&secret) && !is_secret("123") && !is_secret(""));
    }
}
