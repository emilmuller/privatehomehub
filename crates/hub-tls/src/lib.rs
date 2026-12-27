//! Encrypted connections between apps and a hub.
//!
//! A hub proves who it is with its own permanent key instead of a certificate from an authority, because a computer at
//! home has no domain name to get one for. Both ends only speak TLS 1.3 with the post-quantum key exchange
//! X25519MLKEM768, so traffic recorded today stays private even from future quantum computers. The hub's key is a
//! post-quantum one too (ML-DSA-65), so a quantum computer cannot pretend to be the hub either.
//!
//! Between hubs of different homes, where the connection is made by something else, a hub proves with a [`Proof`] who it
//! is.

//!
//! A browser is only ever an app, so there is no [`HubIdentity`] there.

mod app;
#[cfg(not(target_family = "wasm"))]
mod hub;
mod proof;

use std::sync::Arc;

use hub_primitives::sha256;
use hub_protocol::HubKey;
use rustls::{CipherSuite, NamedGroup, crypto::CryptoProvider};

pub use app::{LearnedKey, Trust, client_config};
#[cfg(not(target_family = "wasm"))]
pub use hub::HubIdentity;
pub use proof::Proof;

#[derive(Debug, thiserror::Error)]
pub enum TlsError {
    #[error("this hub was made by an older version that had another kind of identity key, and has to be set up again")]
    OldIdentity,
    #[cfg(not(target_family = "wasm"))]
    #[error("the hub's identity key is damaged")]
    Identity(#[from] rcgen::Error),
    #[error("encrypted connections could not be set up")]
    Setup(#[from] rustls::Error),
}

/// HTTP/2 needs only one connection for everything an app does at the same time.
fn protocols() -> Vec<Vec<u8>> {
    vec![b"h2".to_vec(), b"http/1.1".to_vec()]
}

/// Only what is safe from quantum computers.
fn provider() -> Arc<CryptoProvider> {
    let mut provider = Arc::unwrap_or_clone(hub_primitives::tls());
    provider.cipher_suites.retain(|suite| {
        matches!(suite.suite(), CipherSuite::TLS13_AES_256_GCM_SHA384 | CipherSuite::TLS13_CHACHA20_POLY1305_SHA256)
    });
    provider.kx_groups.retain(|group| group.name() == NamedGroup::X25519MLKEM768);
    Arc::new(provider)
}

/// `key` is in the form certificates have it in, which says what kind of key it is.
fn fingerprint(key: &[u8]) -> HubKey {
    HubKey(sha256(key))
}

#[cfg(test)]
mod tests {
    use rcgen::KeyPair;
    use rustls::{ClientConnection, Error, ServerConnection, pki_types::ServerName};

    use super::*;

    fn handshake(identity: &HubIdentity, trust: Trust) -> Result<(), Error> {
        let name = ServerName::try_from("127.0.0.1").unwrap();
        let mut client = ClientConnection::new(Arc::new(client_config(trust).unwrap()), name).unwrap();
        let mut server = ServerConnection::new(Arc::new(identity.server_config().unwrap())).unwrap();
        while client.is_handshaking() || server.is_handshaking() {
            let mut wire = Vec::new();
            client.write_tls(&mut wire).unwrap();
            server.read_tls(&mut wire.as_slice()).unwrap();
            server.process_new_packets()?;
            let mut wire = Vec::new();
            while server.wants_write() {
                server.write_tls(&mut wire).unwrap();
            }
            let mut wire = wire.as_slice();
            while !wire.is_empty() {
                client.read_tls(&mut wire).unwrap();
                client.process_new_packets()?;
            }
        }
        Ok(())
    }

    fn identity() -> HubIdentity {
        HubIdentity::from_secret(&HubIdentity::generate_secret().unwrap()).unwrap()
    }

    #[test]
    fn an_app_only_connects_to_the_hub_it_knows() {
        let (hub, impostor) = (identity(), identity());
        assert_eq!(handshake(&hub, Trust::Only(hub.key())), Ok(()));
        assert!(handshake(&impostor, Trust::Only(hub.key())).is_err());
    }

    #[test]
    fn a_hub_proves_what_it_says() {
        let (hub, other) = (identity(), identity());
        let proof = hub.prove(b"hello").unwrap();
        assert_eq!(proof.of(b"hello"), Some(hub.key()));
        assert_eq!(proof.of(b"goodbye"), None);
        let stolen = Proof { key: other.prove(b"hello").unwrap().key, signature: proof.signature };
        assert_eq!(stolen.of(b"hello"), None);
    }

    #[test]
    fn an_older_kind_of_key_is_not_called_damaged() {
        let old = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap().serialize_der();
        assert!(matches!(HubIdentity::from_secret(&old), Err(TlsError::OldIdentity)));
        assert!(matches!(HubIdentity::from_secret(b"nonsense"), Err(TlsError::Identity(_))));
    }

    #[test]
    fn an_app_can_learn_the_key_of_an_unknown_hub() {
        let hub = identity();
        let learned = LearnedKey::default();
        handshake(&hub, Trust::Learn(learned.clone())).unwrap();
        assert_eq!(learned.get(), Some(hub.key()));
    }
}
