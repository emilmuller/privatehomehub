//! Encrypted connections between apps and a hub.
//!
//! A hub proves who it is with its own permanent key instead of a certificate from an authority, because a computer at
//! home has no domain name to get one for. Both ends only speak TLS 1.3 with the post-quantum key exchange
//! X25519MLKEM768, so traffic recorded today stays private even from future quantum computers. The hub's key is a
//! post-quantum one too (ML-DSA-65), so a quantum computer cannot pretend to be the hub either.
//!
//! Between hubs of different homes, where the connection is made by something else, a hub proves with a [`Proof`] who it
//! is.

use std::{
    fmt,
    sync::{Arc, Mutex},
};

use aws_lc_rs::digest::{SHA256, digest};
use hub_protocol::HubKey;
use rcgen::{CertificateParams, DnType, KeyPair, PKCS_ML_DSA_65, PublicKeyData, SignatureAlgorithm, SigningKey};
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, DistinguishedName, Error, ServerConfig, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{CryptoProvider, aws_lc_rs as tls, verify_tls13_signature},
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime},
    server::ParsedCertificate,
};
use zeroize::Zeroizing;

#[derive(Debug, thiserror::Error)]
pub enum TlsError {
    #[error("this hub was made by an older version that had another kind of identity key, and has to be set up again")]
    OldIdentity,
    #[error("the hub's identity key is damaged")]
    Identity(#[from] rcgen::Error),
    #[error("encrypted connections could not be set up")]
    Setup(#[from] Error),
}

/// The secret half of a hub's identity. Whoever has it can pretend to be the hub.
pub struct HubIdentity {
    pair: KeyPair,
}

impl HubIdentity {
    /// Creates the secret for a new hub, to be stored and passed to [`HubIdentity::from_secret`].
    pub fn generate_secret() -> Result<Zeroizing<Vec<u8>>, TlsError> {
        Ok(Zeroizing::new(KeyPair::generate_for(&PKCS_ML_DSA_65)?.serialize_der()))
    }

    pub fn from_secret(pkcs8: &[u8]) -> Result<Self, TlsError> {
        let der = PrivatePkcs8KeyDer::from(pkcs8.to_vec());
        match KeyPair::from_pkcs8_der_and_sign_algo(&der, &PKCS_ML_DSA_65) {
            Ok(pair) => Ok(Self { pair }),
            Err(_) if KeyPair::try_from(&der).is_ok() => Err(TlsError::OldIdentity),
            Err(error) => Err(error.into()),
        }
    }

    pub fn key(&self) -> HubKey {
        fingerprint(&self.pair.subject_public_key_info())
    }

    /// Proves to somebody that `message` comes from this hub. Begin it with words that nothing else is signed with.
    pub fn prove(&self, message: &[u8]) -> Result<Proof, TlsError> {
        Ok(Proof { key: self.pair.der_bytes().to_vec(), signature: self.pair.sign(message)? })
    }

    /// TLS settings for the hub. The certificate only exists because TLS wants one. Apps look at nothing but its key.
    pub fn server_config(&self) -> Result<ServerConfig, TlsError> {
        let mut params = CertificateParams::new(vec!["homehub.local".into()])?;
        params.distinguished_name.push(DnType::CommonName, "Private Home Hub");
        let certificate = params.self_signed(&self.pair)?;
        let key = PrivateKeyDer::from(PrivatePkcs8KeyDer::from(self.pair.serialize_der()));
        let mut config = ServerConfig::builder_with_provider(provider())
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_no_client_auth()
            .with_single_cert(vec![certificate.der().clone()], key)?;
        config.alpn_protocols = protocols();
        Ok(config)
    }
}

/// A message was signed by a hub.
pub struct Proof {
    pub key: Vec<u8>,
    pub signature: Vec<u8>,
}

impl Proof {
    /// The hub that signed `message`, or nothing if none did.
    pub fn of(&self, message: &[u8]) -> Option<HubKey> {
        let algorithms = tls::default_provider().signature_verification_algorithms;
        let (_, kinds) = algorithms.mapping.iter().find(|(scheme, _)| *scheme == SignatureScheme::ML_DSA_65)?;
        kinds.first()?.verify_signature(&self.key, message, &self.signature).ok()?;
        Some(fingerprint(&PublicKey(&self.key).subject_public_key_info()))
    }
}

struct PublicKey<'a>(&'a [u8]);

impl PublicKeyData for PublicKey<'_> {
    fn der_bytes(&self) -> &[u8] {
        self.0
    }

    fn algorithm(&self) -> &'static SignatureAlgorithm {
        &PKCS_ML_DSA_65
    }
}

/// Which hub an app is willing to talk to.
#[derive(Clone)]
pub enum Trust {
    /// Only the hub with this key.
    Only(HubKey),
    /// Any hub, and note its key. Only for asking an unknown address who it is: afterwards connect again with
    /// [`Trust::Only`], and let sign-in prove that the key belongs to the real hub.
    Learn(LearnedKey),
}

/// Filled in when a connection with [`Trust::Learn`] is made.
#[derive(Clone, Default)]
pub struct LearnedKey(Arc<Mutex<Option<HubKey>>>);

impl LearnedKey {
    pub fn get(&self) -> Option<HubKey> {
        *self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// TLS settings for an app.
pub fn client_config(trust: Trust) -> Result<ClientConfig, TlsError> {
    let provider = provider();
    let verifier = Arc::new(HubVerifier { trust, provider: provider.clone() });
    let mut config = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous() // "Dangerous" is rustls's name for any custom check. Ours is stricter than the usual one.
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    config.enable_sni = false;
    config.alpn_protocols = protocols();
    Ok(config)
}

/// HTTP/2 needs only one connection for everything an app does at the same time.
fn protocols() -> Vec<Vec<u8>> {
    vec![b"h2".to_vec(), b"http/1.1".to_vec()]
}

fn provider() -> Arc<CryptoProvider> {
    Arc::new(CryptoProvider {
        cipher_suites: vec![
            tls::cipher_suite::TLS13_AES_256_GCM_SHA384,
            tls::cipher_suite::TLS13_CHACHA20_POLY1305_SHA256,
        ],
        kx_groups: vec![tls::kx_group::X25519MLKEM768],
        ..tls::default_provider()
    })
}

struct HubVerifier {
    trust: Trust,
    provider: Arc<CryptoProvider>,
}

impl fmt::Debug for HubVerifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HubVerifier")
    }
}

impl ServerCertVerifier for HubVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        let key = hub_key(end_entity)?;
        match &self.trust {
            Trust::Only(expected) if *expected != key => {
                return Err(CertificateError::ApplicationVerificationFailure.into());
            }
            Trust::Only(_) => {}
            Trust::Learn(learned) => *learned.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(key),
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _certificate: &CertificateDer<'_>,
        _signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Err(Error::General("only TLS 1.3 is allowed".into()))
    }

    // Proves that the other side holds the secret half of the key checked above.
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(message, certificate, signature, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ML_DSA_65]
    }

    fn root_hint_subjects(&self) -> Option<&[DistinguishedName]> {
        None
    }
}

/// What apps know the owner of this certificate by.
fn hub_key(certificate: &CertificateDer<'_>) -> Result<HubKey, Error> {
    Ok(fingerprint(&ParsedCertificate::try_from(certificate)?.subject_public_key_info()))
}

/// `key` is in the form certificates have it in, which says what kind of key it is.
fn fingerprint(key: &[u8]) -> HubKey {
    HubKey(digest(&SHA256, key).as_ref().try_into().expect("SHA-256 is 32 bytes"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::{ClientConnection, ServerConnection};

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
