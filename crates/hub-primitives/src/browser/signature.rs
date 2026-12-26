//! Which signatures TLS accepts. A page never meets a certificate of the internet here, because the browser itself
//! connects to relays. So these are the ones of our own: Ed25519 between endpoints, and ML-DSA-65 of hubs.

use rustls::{SignatureScheme, crypto::WebPkiSupportedAlgorithms};
use rustls_pki_types::{AlgorithmIdentifier, InvalidSignature, SignatureVerificationAlgorithm, alg_id};

use super::ml_dsa_65_verify;

pub static ALGORITHMS: WebPkiSupportedAlgorithms = WebPkiSupportedAlgorithms {
    all: &[webpki::ring::ED25519, &MlDsa65],
    mapping: &[(SignatureScheme::ED25519, &[webpki::ring::ED25519]), (SignatureScheme::ML_DSA_65, &[&MlDsa65])],
};

#[derive(Debug)]
struct MlDsa65;

impl SignatureVerificationAlgorithm for MlDsa65 {
    fn verify_signature(&self, public: &[u8], message: &[u8], signature: &[u8]) -> Result<(), InvalidSignature> {
        ml_dsa_65_verify(public, message, signature).map_err(|_| InvalidSignature)
    }

    fn public_key_alg_id(&self) -> AlgorithmIdentifier {
        alg_id::ML_DSA_65
    }

    fn signature_alg_id(&self) -> AlgorithmIdentifier {
        alg_id::ML_DSA_65
    }
}
