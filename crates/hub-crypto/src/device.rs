//! Device keys and signed requests (DPoP, RFC 9449).
//!
//! Each device has its own P-256 key, the one kind of key that secure hardware on Windows, Mac, iPhone and Android can
//! all hold, so it can move into hardware later without a protocol change. Every request carries a short proof signed
//! with that key. Proofs include a nonce from the hub, so the clocks of the two machines do not have to agree.

use std::fmt;

use aws_lc_rs::{
    rand::SystemRandom,
    signature::{ECDSA_P256_SHA256_FIXED, ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair, UnparsedPublicKey},
};
use data_encoding::BASE64URL_NOPAD;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::secret::{new_secret, sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ProofError {
    #[error("the device key is damaged")]
    Key,
    #[error("the request is not signed correctly")]
    Invalid,
}

pub struct DeviceKey {
    pair: EcdsaKeyPair,
    pkcs8: Zeroizing<Vec<u8>>,
}

impl DeviceKey {
    pub fn generate() -> Self {
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new())
            .expect("the operating system provides random numbers");
        Self::from_bytes(pkcs8.as_ref()).expect("a new key is valid")
    }

    pub fn from_bytes(pkcs8: &[u8]) -> Result<Self, ProofError> {
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8).map_err(|_| ProofError::Key)?;
        Ok(Self { pair, pkcs8: Zeroizing::new(pkcs8.to_vec()) })
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.pkcs8
    }

    pub fn public_key(&self) -> DevicePublicKey {
        DevicePublicKey::from_bytes(self.pair.public_key().as_ref()).expect("our own public key is valid")
    }

    /// Signs one request. `url` is the address without query or fragment.
    pub fn sign(&self, method: &str, url: &str, token: &str, nonce: &str) -> String {
        let header = Header { typ: TYP.into(), alg: ALG.into(), jwk: self.public_key().jwk() };
        let claims = Claims {
            jti: new_secret(),
            htm: method.into(),
            htu: url.into(),
            ath: BASE64URL_NOPAD.encode(&sha256(token.as_bytes())),
            nonce: nonce.into(),
        };
        let encode = |json: serde_json::Result<Vec<u8>>| BASE64URL_NOPAD.encode(&json.expect("plain strings"));
        let message = format!("{}.{}", encode(serde_json::to_vec(&header)), encode(serde_json::to_vec(&claims)));
        let signature =
            self.pair.sign(&SystemRandom::new(), message.as_bytes()).expect("signing with a valid key works");
        format!("{message}.{}", BASE64URL_NOPAD.encode(signature.as_ref()))
    }
}

impl fmt::Debug for DeviceKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DeviceKey(..)")
    }
}

/// An uncompressed P-256 point: the byte 4, then x and y.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DevicePublicKey([u8; 65]);

impl DevicePublicKey {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ProofError> {
        let bytes: [u8; 65] = bytes.try_into().map_err(|_| ProofError::Key)?;
        // Parsing checks that the point is on the curve.
        let parsed = aws_lc_rs::signature::ParsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, bytes);
        if bytes[0] != 4 || parsed.is_err() {
            return Err(ProofError::Key);
        }
        Ok(Self(bytes))
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    fn jwk(&self) -> Jwk {
        Jwk {
            crv: CRV.into(),
            kty: KTY.into(),
            x: BASE64URL_NOPAD.encode(&self.0[1..33]),
            y: BASE64URL_NOPAD.encode(&self.0[33..]),
        }
    }

    /// The standard fingerprint of the key (RFC 7638).
    pub fn thumbprint(&self) -> [u8; 32] {
        // The standard wants the members in alphabetical order without spaces, which is how `Jwk` is declared.
        sha256(&serde_json::to_vec(&self.jwk()).expect("plain strings"))
    }
}

/// A proof whose signature is valid. The caller still has to compare it with the request and the session.
#[derive(Debug, PartialEq, Eq)]
pub struct Proof {
    pub key: DevicePublicKey,
    /// Different for every request, to spot repeats.
    pub id: String,
    pub method: String,
    pub url: String,
    pub nonce: String,
    token_hash: String,
}

impl Proof {
    pub fn verify(proof: &str) -> Result<Self, ProofError> {
        let (message, signature) = proof.rsplit_once('.').ok_or(ProofError::Invalid)?;
        let (header, claims) = message.split_once('.').ok_or(ProofError::Invalid)?;
        let header: Header = decode(header)?;
        if header.typ != TYP || header.alg != ALG || header.jwk.kty != KTY || header.jwk.crv != CRV {
            return Err(ProofError::Invalid);
        }
        let point = [vec![4], decode_bytes(&header.jwk.x)?, decode_bytes(&header.jwk.y)?].concat();
        let key = DevicePublicKey::from_bytes(&point).map_err(|_| ProofError::Invalid)?;
        UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, key.as_bytes())
            .verify(message.as_bytes(), &decode_bytes(signature)?)
            .map_err(|_| ProofError::Invalid)?;
        let claims: Claims = decode(claims)?;
        Ok(Self {
            key,
            id: claims.jti,
            method: claims.htm,
            url: claims.htu,
            nonce: claims.nonce,
            token_hash: claims.ath,
        })
    }

    pub fn is_for_token(&self, token: &str) -> bool {
        self.token_hash == BASE64URL_NOPAD.encode(&sha256(token.as_bytes()))
    }
}

const TYP: &str = "dpop+jwt";
const ALG: &str = "ES256";
const KTY: &str = "EC";
const CRV: &str = "P-256";

#[derive(Serialize, Deserialize)]
struct Header {
    typ: String,
    alg: String,
    jwk: Jwk,
}

#[derive(Serialize, Deserialize)]
struct Jwk {
    crv: String,
    kty: String,
    x: String,
    y: String,
}

#[derive(Serialize, Deserialize)]
struct Claims {
    jti: String,
    htm: String,
    htu: String,
    ath: String,
    nonce: String,
}

fn decode_bytes(text: &str) -> Result<Vec<u8>, ProofError> {
    BASE64URL_NOPAD.decode(text.as_bytes()).map_err(|_| ProofError::Invalid)
}

fn decode<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, ProofError> {
    serde_json::from_slice(&decode_bytes(text)?).map_err(|_| ProofError::Invalid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_proof_names_the_request_the_token_and_the_device() {
        let key = DeviceKey::generate();
        let restored = DeviceKey::from_bytes(key.as_bytes()).unwrap();
        let proof = Proof::verify(&restored.sign("GET", "https://hub/v1/me", "token", "nonce")).unwrap();
        assert_eq!(proof.key, key.public_key());
        assert_eq!((proof.method.as_str(), proof.url.as_str()), ("GET", "https://hub/v1/me"));
        assert_eq!(proof.nonce, "nonce");
        assert!(proof.is_for_token("token"));
        assert!(!proof.is_for_token("other token"));
    }

    #[test]
    fn a_changed_proof_is_rejected() {
        let proof = DeviceKey::generate().sign("GET", "https://hub/v1/me", "token", "nonce");
        let mut parts: Vec<_> = proof.split('.').map(String::from).collect();
        let claims = String::from_utf8(BASE64URL_NOPAD.decode(parts[1].as_bytes()).unwrap()).unwrap();
        parts[1] = BASE64URL_NOPAD.encode(claims.replace("GET", "DELETE").as_bytes());
        assert_eq!(Proof::verify(&parts.join(".")), Err(ProofError::Invalid));
    }

    #[test]
    fn unsigned_tokens_are_rejected() {
        let proof = DeviceKey::generate().sign("GET", "https://hub/v1/me", "token", "nonce");
        let header = BASE64URL_NOPAD.encode(br#"{"typ":"dpop+jwt","alg":"none"}"#);
        let claims = proof.split('.').nth(1).unwrap();
        assert_eq!(Proof::verify(&format!("{header}.{claims}.")), Err(ProofError::Invalid));
    }
}
