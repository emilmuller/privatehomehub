//! Who somebody is in chats, and which devices are theirs.

use hub_crypto::account::AccountKey;
use hub_primitives::{MlDsa65, ml_dsa_65_verify, sha512};
pub use hub_protocol::chats::Address;
use hub_protocol::{Bytes, chats::PublicIdentity};
use openmls_traits::{crypto::OpenMlsCrypto, types::HpkeKeyPair};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Error, group::SUITE};

/// The secret half of an identity. Every device of a person can work it out from the account key.
pub struct Identity {
    pub address: Address,
    signing: MlDsa65,
    pub(crate) sealing: HpkeKeyPair,
}

impl Identity {
    pub fn new(crypto: &impl OpenMlsCrypto, address: Address, account_key: &AccountKey) -> Result<Self, Error> {
        let seed = account_key.derive("chat identity: signing");
        let signing = MlDsa65::from_seed(&seed);
        let seed = account_key.derive("chat identity: sealing");
        let sealing = crypto.derive_hpke_keypair(SUITE.hpke_config(), seed.as_slice()).map_err(|_| Error::Keys)?;
        Ok(Self { address, signing, sealing })
    }

    pub fn public(&self) -> PublicIdentity {
        PublicIdentity { signing: self.signing.public().into(), sealing: self.sealing.public.clone().into() }
    }

    /// Vouches for a device of this person.
    pub fn certify(&self, device: Uuid, device_key: &[u8]) -> Certificate {
        let unsigned = Certificate { address: self.address, device, signature: Bytes::default() };
        Certificate { signature: self.signing.sign(&unsigned.message(device_key)).into(), ..unsigned }
    }
}

/// Says that a device belongs to somebody. It is the credential of the device in every group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Certificate {
    pub address: Address,
    pub device: Uuid,
    signature: Bytes,
}

impl Certificate {
    fn message(&self, device_key: &[u8]) -> Vec<u8> {
        let mut message = b"private home hub chat device v1".to_vec();
        message.extend_from_slice(&self.address.home.0);
        message.extend_from_slice(self.address.account.as_bytes());
        message.extend_from_slice(self.device.as_bytes());
        message.extend_from_slice(device_key);
        message
    }

    pub fn is_valid(&self, identity: &PublicIdentity, device_key: &[u8]) -> bool {
        ml_dsa_65_verify(identity.signing.as_ref(), &self.message(device_key), self.signature.as_ref()).is_ok()
    }

    pub(crate) fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("plain data")
    }

    pub(crate) fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        serde_json::from_slice(bytes).map_err(|_| Error::Forged("a device without a certificate"))
    }
}

/// A number two people can compare to be sure that nobody sits between them, such as the hub's computer. Both see the
/// same one, whoever asks.
pub fn safety_number(one: &PublicIdentity, other: &PublicIdentity) -> String {
    let fingerprint = |identity: &PublicIdentity| {
        let (signing, sealing) = (identity.signing.as_ref(), identity.sealing.as_ref());
        let hash = sha512(&[b"private home hub safety number v1", signing, sealing].concat());
        // Six groups of five digits, as in Signal.
        let groups = hash.chunks(5).take(6).map(|part| {
            let number = part.iter().fold(0u64, |number, byte| number << 8 | u64::from(*byte));
            format!("{:05}", number % 100_000)
        });
        groups.collect::<Vec<_>>().join(" ")
    };
    let mut both = [fingerprint(one), fingerprint(other)];
    both.sort();
    both.join(" ")
}
