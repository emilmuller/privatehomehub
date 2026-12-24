//! What locks the account key for a passkey.

use aws_lc_rs::{aead::AES_256_GCM_SIV, hkdf};
use hub_protocol::HubKey;
use zeroize::Zeroizing;

use crate::password::ExportKey;

/// Follows from the secret of a passkey, and takes the place of what follows from a password. A passkey tells the same
/// secret wherever it is asked, so this makes it a different one for each hub.
pub fn export_key(secret: &[u8], hub: &HubKey) -> ExportKey {
    let mut key = Zeroizing::new(vec![0; 32]);
    hkdf::Salt::new(hkdf::HKDF_SHA512, b"private home hub passkey v1")
        .extract(secret)
        .expand(&[&hub.0], &AES_256_GCM_SIV)
        .and_then(|okm| okm.fill(&mut key))
        .expect("32 bytes is a valid HKDF length");
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_hub_has_its_own() {
        let (one, other) = (HubKey([1; 32]), HubKey([2; 32]));
        assert_eq!(export_key(b"secret", &one), export_key(b"secret", &one));
        assert_ne!(export_key(b"secret", &one), export_key(b"secret", &other));
        assert_ne!(export_key(b"secret", &one), export_key(b"another", &one));
    }
}
