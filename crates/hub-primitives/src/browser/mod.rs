//! What is there instead of AWS-LC in a browser. The names and what they do are those of `native`.

mod key_exchange;
mod signature;

use std::sync::Arc;

use aes_gcm_siv::{AeadInPlace, Aes256GcmSiv, KeyInit};
use libcrux_ml_dsa::ml_dsa_65::{
    self as ml_dsa, MLDSA65KeyPair, MLDSA65Signature, MLDSA65SigningKey, MLDSA65VerificationKey,
};
use ring::{
    digest, hkdf,
    rand::{SecureRandom, SystemRandom},
    signature::{
        ECDSA_P256_SHA256_FIXED, ECDSA_P256_SHA256_FIXED_SIGNING, ED25519, EcdsaKeyPair, Ed25519KeyPair, KeyPair,
        UnparsedPublicKey,
    },
};
use rustls::crypto::{CryptoProvider, ring as tls};
use zeroize::{Zeroize, Zeroizing};

use crate::{Mismatch, NONCE, Result, TAG};

/// Fills it with random bytes from the browser.
pub fn random(bytes: &mut [u8]) {
    SystemRandom::new().fill(bytes).expect("the browser provides random numbers");
}

pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    digest::digest(&digest::SHA256, bytes).as_ref().try_into().expect("SHA-256 is 32 bytes")
}

pub fn sha512(bytes: &[u8]) -> [u8; 64] {
    digest::digest(&digest::SHA512, bytes).as_ref().try_into().expect("SHA-512 is 64 bytes")
}

/// A new key from a secret, for what `info` says (HKDF with SHA-512).
pub fn derive(salt: &[u8], secret: &[u8], info: &[u8]) -> Zeroizing<[u8; 32]> {
    struct Length;
    impl hkdf::KeyType for Length {
        fn len(&self) -> usize {
            32
        }
    }
    let mut key = Zeroizing::new([0; 32]);
    hkdf::Salt::new(hkdf::HKDF_SHA512, salt)
        .extract(secret)
        .expand(&[info], Length)
        .and_then(|okm| okm.fill(key.as_mut()))
        .expect("32 bytes is a valid HKDF length");
    key
}

/// AES-256-GCM-SIV.
pub struct Siv(Aes256GcmSiv);

impl Siv {
    pub fn new(key: &[u8; 32]) -> Self {
        Self(Aes256GcmSiv::new(key.into()))
    }

    pub fn seal(&self, nonce: [u8; NONCE], place: &[u8], data: &mut [u8]) -> [u8; TAG] {
        let tag = self.0.encrypt_in_place_detached(&nonce.into(), place, data);
        tag.expect("nobody seals more than 64 gigabytes at once").into()
    }

    /// Opens it where it is and leaves the tag at the end.
    pub fn open<'a>(&self, nonce: [u8; NONCE], place: &[u8], sealed: &'a mut [u8]) -> Result<&'a mut [u8]> {
        let (data, tag) = sealed.split_last_chunk_mut::<TAG>().ok_or(Mismatch)?;
        let tag = (*tag).into();
        self.0.decrypt_in_place_detached(&nonce.into(), place, data, &tag).map_err(|_| Mismatch)?;
        Ok(data)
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
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new())
            .expect("the browser provides random numbers");
        Zeroizing::new(pkcs8.as_ref().to_vec())
    }

    pub fn from_pkcs8(pkcs8: &[u8]) -> Result<Self> {
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8, &SystemRandom::new());
        pair.map(Self).map_err(|_| Mismatch)
    }

    /// The byte 4, then x and y.
    pub fn public(&self) -> [u8; 65] {
        self.0.public_key().as_ref().try_into().expect("an uncompressed point is 65 bytes")
    }

    pub fn sign(&self, message: &[u8]) -> Vec<u8> {
        self.0.sign(&SystemRandom::new(), message).expect("signing with a valid key works").as_ref().to_vec()
    }
}

/// Whether this is a point on the curve, written as [`P256::public`] does.
pub fn is_p256(public: &[u8; 65]) -> bool {
    use ring::agreement::{ECDH_P256, EphemeralPrivateKey, UnparsedPublicKey, agree_ephemeral};
    // There is nothing in `ring` that only looks at a point, but agreeing on a key with one begins with that.
    let ours = EphemeralPrivateKey::generate(&ECDH_P256, &SystemRandom::new());
    let agree = |ours| agree_ephemeral(ours, &UnparsedPublicKey::new(&ECDH_P256, public), |_| ());
    public[0] == 4 && ours.and_then(agree).is_ok()
}

pub fn p256_verify(public: &[u8; 65], message: &[u8], signature: &[u8]) -> Result<()> {
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, public).verify(message, signature).map_err(|_| Mismatch)
}

/// ML-DSA-65, which a quantum computer cannot forge.
pub struct MlDsa65 {
    public: MLDSA65VerificationKey,
    signing: Zeroizing<[u8; MLDSA65SigningKey::len()]>,
}

impl MlDsa65 {
    pub fn from_seed(seed: &[u8; 32]) -> Self {
        let MLDSA65KeyPair { signing_key, verification_key } = ml_dsa::generate_key_pair(*seed);
        let mut bytes = *signing_key.as_ref();
        let signing = Zeroizing::new(bytes);
        bytes.zeroize();
        Self { public: verification_key, signing }
    }

    pub fn public(&self) -> Vec<u8> {
        self.public.as_ref().to_vec()
    }

    pub fn sign(&self, message: &[u8]) -> Vec<u8> {
        let mut chance = [0; 32];
        random(&mut chance);
        let signature = ml_dsa::sign(&MLDSA65SigningKey::new(*self.signing), message, b"", chance);
        signature.expect("signing with a valid key works").as_ref().to_vec()
    }
}

pub fn ml_dsa_65_verify(public: &[u8], message: &[u8], signature: &[u8]) -> Result<()> {
    let public = MLDSA65VerificationKey::new(public.try_into().map_err(|_| Mismatch)?);
    let signature = MLDSA65Signature::new(signature.try_into().map_err(|_| Mismatch)?);
    ml_dsa::verify(&public, message, b"", &signature).map_err(|_| Mismatch)
}

/// Everything for TLS. It prefers what is safe from quantum computers for agreeing on a key.
pub fn tls() -> Arc<CryptoProvider> {
    use tls::cipher_suite::{TLS13_AES_128_GCM_SHA256, TLS13_AES_256_GCM_SHA384, TLS13_CHACHA20_POLY1305_SHA256};
    #[expect(deprecated, reason = "it has nothing against quantum computers, and gets that here")]
    let provider = tls::default_provider();
    Arc::new(CryptoProvider {
        // AES is slow without the instructions that processors have for it, and a page does not get to those. The
        // smallest one is what QUIC begins with.
        cipher_suites: vec![TLS13_CHACHA20_POLY1305_SHA256, TLS13_AES_256_GCM_SHA384, TLS13_AES_128_GCM_SHA256],
        kx_groups: vec![&key_exchange::X25519MlKem768, tls::kx_group::X25519],
        signature_verification_algorithms: signature::ALGORITHMS,
        ..provider
    })
}
