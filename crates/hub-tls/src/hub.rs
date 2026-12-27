//! The side of the hub.

use hub_protocol::HubKey;
use rcgen::{CertificateParams, DnType, KeyPair, PKCS_ML_DSA_65, PublicKeyData, SigningKey};
use rustls::{
    ServerConfig,
    pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer},
};
use zeroize::Zeroizing;

use crate::{Proof, TlsError, fingerprint, protocols, provider};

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
