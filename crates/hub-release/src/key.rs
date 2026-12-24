use std::{fmt, str::FromStr};

use aws_lc_rs::{
    digest, hkdf,
    signature::{ED25519, Ed25519KeyPair, KeyPair, ML_DSA_65, ML_DSA_65_SIGNING, PqdsaKeyPair, UnparsedPublicKey},
};
use data_encoding::HEXLOWER;
use hub_protocol::Bytes;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{Error, Result};

/// Belongs to every signature, so that none of them means anything elsewhere.
const PURPOSE: &[u8] = b"private home hub release v1\0";

/// Signs releases. Whoever has it can put programs on the computers of everybody who uses the hub.
///
/// It is two keys that follow from one secret. A signature is only good if both agree, so a release stays genuine even
/// if somebody finds a way to forge one of them: Ed25519 with a quantum computer, or ML-DSA because it is still young.
pub struct ReleaseKey {
    classic: Ed25519KeyPair,
    quantum_safe: PqdsaKeyPair,
}

/// The public halves. They come with every release, and programs only know their fingerprint.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicKeys {
    ed25519: Bytes,
    ml_dsa_65: Bytes,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Signatures {
    ed25519: Bytes,
    ml_dsa_65: Bytes,
}

/// SHA-256 over both public keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fingerprint([u8; 32]);

impl ReleaseKey {
    pub fn new(secret: &[u8; 32]) -> Result<Self> {
        let classic = Ed25519KeyPair::from_seed_unchecked(derive(secret, b"ed25519")?.as_slice());
        let quantum_safe = PqdsaKeyPair::from_seed(&ML_DSA_65_SIGNING, derive(secret, b"ml-dsa-65")?.as_slice());
        Ok(Self { classic: classic.map_err(|_| Error::Key)?, quantum_safe: quantum_safe.map_err(|_| Error::Key)? })
    }

    /// What programs know this key by.
    pub fn fingerprint(&self) -> Fingerprint {
        self.public().fingerprint()
    }

    pub(crate) fn public(&self) -> PublicKeys {
        PublicKeys {
            ed25519: self.classic.public_key().as_ref().to_vec().into(),
            ml_dsa_65: self.quantum_safe.public_key().as_ref().to_vec().into(),
        }
    }

    pub(crate) fn sign(&self, text: &str) -> Result<Signatures> {
        let message = message(text);
        let mut ml_dsa_65 = vec![0; ML_DSA_65_SIGNING.signature_len()];
        self.quantum_safe.sign(&message, &mut ml_dsa_65).map_err(|_| Error::Key)?;
        Ok(Signatures { ed25519: self.classic.sign(&message).as_ref().to_vec().into(), ml_dsa_65: ml_dsa_65.into() })
    }
}

impl PublicKeys {
    pub(crate) fn fingerprint(&self) -> Fingerprint {
        let mut hash = digest::Context::new(&digest::SHA256);
        hash.update(self.ed25519.as_ref());
        hash.update(self.ml_dsa_65.as_ref());
        Fingerprint(hash.finish().as_ref().try_into().expect("SHA-256 has 32 bytes"))
    }

    pub(crate) fn have_signed(&self, text: &str, signatures: &Signatures) -> bool {
        let message = message(text);
        let classic = UnparsedPublicKey::new(&ED25519, &self.ed25519).verify(&message, signatures.ed25519.as_ref());
        let quantum_safe =
            UnparsedPublicKey::new(&ML_DSA_65, &self.ml_dsa_65).verify(&message, signatures.ml_dsa_65.as_ref());
        classic.is_ok() && quantum_safe.is_ok()
    }
}

impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&HEXLOWER.encode(&self.0))
    }
}

impl FromStr for Fingerprint {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self> {
        let bytes = HEXLOWER.decode(text.trim().as_bytes()).map_err(|_| Error::Key)?;
        Ok(Self(bytes.try_into().map_err(|_| Error::Key)?))
    }
}

fn message(text: &str) -> Vec<u8> {
    [PURPOSE, text.as_bytes()].concat()
}

fn derive(secret: &[u8; 32], name: &[u8]) -> Result<Zeroizing<[u8; 32]>> {
    let mut key = Zeroizing::new([0; 32]);
    hkdf::Salt::new(hkdf::HKDF_SHA256, PURPOSE)
        .extract(secret)
        .expand(&[name], hkdf::HKDF_SHA256)
        .and_then(|key_material| key_material.fill(key.as_mut_slice()))
        .map_err(|_| Error::Key)?;
    Ok(key)
}
