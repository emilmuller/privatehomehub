//! The side of the app.

use std::{
    fmt,
    sync::{Arc, Mutex},
};

use hub_protocol::HubKey;
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, DistinguishedName, Error, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{CryptoProvider, verify_tls13_signature},
    pki_types::{CertificateDer, ServerName, UnixTime},
    server::ParsedCertificate,
};

use crate::{TlsError, fingerprint, protocols, provider};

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
