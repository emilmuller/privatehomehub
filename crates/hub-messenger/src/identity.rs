//! Who somebody is in chats, and which devices are theirs.

use aws_lc_rs::{
    digest,
    signature::{KeyPair, ML_DSA_65, ML_DSA_65_SIGNING, PqdsaKeyPair, UnparsedPublicKey},
};
use hub_crypto::account::AccountKey;
use hub_protocol::{Bytes, HubKey, chats::PublicIdentity};
use openmls_traits::{crypto::OpenMlsCrypto, types::HpkeKeyPair};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Error, group::SUITE};

/// Where to find somebody: a home and an account in it. Chats across homes only need this to work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Address {
    pub home: HubKey,
    pub account: Uuid,
}

/// The secret half of an identity. Every device of a person can work it out from the account key.
pub struct Identity {
    pub address: Address,
    signing: PqdsaKeyPair,
    pub(crate) sealing: HpkeKeyPair,
}

impl Identity {
    pub fn new(crypto: &impl OpenMlsCrypto, address: Address, account_key: &AccountKey) -> Result<Self, Error> {
        let seed = account_key.derive("chat identity: signing");
        let signing = PqdsaKeyPair::from_seed(&ML_DSA_65_SIGNING, seed.as_slice()).map_err(|_| Error::Keys)?;
        let seed = account_key.derive("chat identity: sealing");
        let sealing = crypto.derive_hpke_keypair(SUITE.hpke_config(), seed.as_slice()).map_err(|_| Error::Keys)?;
        Ok(Self { address, signing, sealing })
    }

    pub fn public(&self) -> PublicIdentity {
        PublicIdentity {
            signing: self.signing.public_key().as_ref().to_vec().into(),
            sealing: self.sealing.public.clone().into(),
        }
    }

    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, Error> {
        let mut signature = vec![0; ML_DSA_65_SIGNING.signature_len()];
        self.signing.sign(message, &mut signature).map_err(|_| Error::Keys)?;
        Ok(signature)
    }

    /// Vouches for a device of this person.
    pub fn certify(&self, device: Uuid, device_key: &[u8]) -> Result<Certificate, Error> {
        let unsigned = Certificate { address: self.address, device, signature: Bytes::default() };
        let signature = self.sign(&unsigned.message(device_key))?.into();
        Ok(Certificate { signature, ..unsigned })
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
        UnparsedPublicKey::new(&ML_DSA_65, identity.signing.as_ref())
            .verify(&self.message(device_key), self.signature.as_ref())
            .is_ok()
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
        let mut hash = digest::Context::new(&digest::SHA512);
        hash.update(b"private home hub safety number v1");
        hash.update(identity.signing.as_ref());
        hash.update(identity.sealing.as_ref());
        let hash = hash.finish();
        // Six groups of five digits, as in Signal.
        let groups = hash.as_ref().chunks(5).take(6).map(|part| {
            let number = part.iter().fold(0u64, |number, byte| number << 8 | u64::from(*byte));
            format!("{:05}", number % 100_000)
        });
        groups.collect::<Vec<_>>().join(" ")
    };
    let mut both = [fingerprint(one), fingerprint(other)];
    both.sort();
    both.join(" ")
}
