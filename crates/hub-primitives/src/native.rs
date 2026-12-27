//! AWS-LC.

use std::sync::Arc;

use aws_lc_rs::{
    aead::{AES_256_GCM_SIV, Aad, LessSafeKey, Nonce, UnboundKey},
    digest, hkdf, rand,
    signature::{
        ECDSA_P256_SHA256_FIXED, ECDSA_P256_SHA256_FIXED_SIGNING, ED25519, EcdsaKeyPair, Ed25519KeyPair, KeyPair,
        ML_DSA_65, ML_DSA_65_SIGNING, ParsedPublicKey, PqdsaKeyPair, UnparsedPublicKey,
    },
};
use rustls::crypto::{CryptoProvider, aws_lc_rs as tls};
use zeroize::Zeroizing;

use crate::{ML_DSA_65_SIGNATURE, Mismatch, NONCE, Result, TAG};

/// Fills it with random bytes from the operating system.
pub fn random(bytes: &mut [u8]) {
    // Failure would mean the operating system has no randomness left to give. Nothing safe can follow that.
    rand::fill(bytes).expect("the operating system provides random numbers");
}

pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    digest::digest(&digest::SHA256, bytes).as_ref().try_into().expect("SHA-256 is 32 bytes")
}

pub fn sha512(bytes: &[u8]) -> [u8; 64] {
    digest::digest(&digest::SHA512, bytes).as_ref().try_into().expect("SHA-512 is 64 bytes")
}

/// A new key from a secret, for what `info` says (HKDF with SHA-512).
pub fn derive(salt: &[u8], secret: &[u8], info: &[u8]) -> Zeroizing<[u8; 32]> {
    let mut key = Zeroizing::new([0; 32]);
    hkdf::Salt::new(hkdf::HKDF_SHA512, salt)
        .extract(secret)
        .expand(&[info], &AES_256_GCM_SIV)
        .and_then(|okm| okm.fill(key.as_mut()))
        .expect("32 bytes is a valid HKDF length");
    key
}

/// AES-256-GCM-SIV.
pub struct Siv(LessSafeKey);

impl Siv {
    pub fn new(key: &[u8; 32]) -> Self {
        Self(LessSafeKey::new(UnboundKey::new(&AES_256_GCM_SIV, key).expect("the key is 32 bytes")))
    }

    pub fn seal(&self, nonce: [u8; NONCE], place: &[u8], data: &mut [u8]) -> [u8; TAG] {
        self.0
            .seal_in_place_separate_tag(Nonce::assume_unique_for_key(nonce), Aad::from(place), data)
            .expect("nobody seals more than 64 gigabytes at once")
            .as_ref()
            .try_into()
            .expect("the tag is 16 bytes")
    }

    /// Opens it where it is and leaves the tag at the end.
    pub fn open<'a>(&self, nonce: [u8; NONCE], place: &[u8], sealed: &'a mut [u8]) -> Result<&'a mut [u8]> {
        self.0.open_in_place(Nonce::assume_unique_for_key(nonce), Aad::from(place), sealed).map_err(|_| Mismatch)
    }
}

/// The public half of an Ed25519 key.
pub fn ed25519_public(seed: &[u8; 32]) -> [u8; 32] {
    let pair = Ed25519KeyPair::from_seed_unchecked(seed).expect("any 32 bytes are a seed");
    pair.public_key().as_ref().try_into().expect("an Ed25519 key is 32 bytes")
}

pub fn ed25519_sign(seed: &[u8; 32], message: &[u8]) -> [u8; 64] {
    let pair = Ed25519KeyPair::from_seed_unchecked(seed).expect("any 32 bytes are a seed");
    pair.sign(message).as_ref().try_into().expect("an Ed25519 signature is 64 bytes")
}

pub fn ed25519_verify(public: &[u8; 32], message: &[u8], signature: &[u8]) -> Result<()> {
    UnparsedPublicKey::new(&ED25519, public).verify(message, signature).map_err(|_| Mismatch)
}

/// ECDSA with P-256 and SHA-256.
pub struct P256(EcdsaKeyPair);

impl P256 {
    /// A new one as PKCS #8.
    pub fn generate() -> Zeroizing<Vec<u8>> {
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rand::SystemRandom::new())
            .expect("the operating system provides random numbers");
        Zeroizing::new(pkcs8.as_ref().to_vec())
    }

    pub fn from_pkcs8(pkcs8: &[u8]) -> Result<Self> {
        EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8).map(Self).map_err(|_| Mismatch)
    }

    /// The byte 4, then x and y.
    pub fn public(&self) -> [u8; 65] {
        self.0.public_key().as_ref().try_into().expect("an uncompressed point is 65 bytes")
    }

    pub fn sign(&self, message: &[u8]) -> Vec<u8> {
        let signature = self.0.sign(&rand::SystemRandom::new(), message);
        signature.expect("signing with a valid key works").as_ref().to_vec()
    }
}

/// Whether this is a point on the curve, written as [`P256::public`] does.
pub fn is_p256(public: &[u8; 65]) -> bool {
    public[0] == 4 && ParsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, public).is_ok()
}

pub fn p256_verify(public: &[u8; 65], message: &[u8], signature: &[u8]) -> Result<()> {
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, public).verify(message, signature).map_err(|_| Mismatch)
}

/// ML-DSA-65, which a quantum computer cannot forge.
pub struct MlDsa65(PqdsaKeyPair);

impl MlDsa65 {
    pub fn from_seed(seed: &[u8; 32]) -> Self {
        Self(PqdsaKeyPair::from_seed(&ML_DSA_65_SIGNING, seed).expect("any 32 bytes are a seed"))
    }

    pub fn public(&self) -> Vec<u8> {
        self.0.public_key().as_ref().to_vec()
    }

    pub fn sign(&self, message: &[u8]) -> Vec<u8> {
        let mut signature = vec![0; ML_DSA_65_SIGNATURE];
        self.0.sign(message, &mut signature).expect("signing with a valid key works");
        signature
    }
}

pub fn ml_dsa_65_verify(public: &[u8], message: &[u8], signature: &[u8]) -> Result<()> {
    UnparsedPublicKey::new(&ML_DSA_65, public).verify(message, signature).map_err(|_| Mismatch)
}

/// Everything for TLS. It prefers what is safe from quantum computers for agreeing on a key.
pub fn tls() -> Arc<CryptoProvider> {
    Arc::new(CryptoProvider {
        kx_groups: vec![tls::kx_group::X25519MLKEM768, tls::kx_group::X25519],
        ..tls::default_provider()
    })
}
