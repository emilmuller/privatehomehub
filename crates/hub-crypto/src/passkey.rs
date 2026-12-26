//! What locks the account key for a passkey, and what a passkey signs in a browser.

use hub_primitives::{derive, sha256};
use hub_protocol::HubKey;
use jiff::Timestamp;
use zeroize::Zeroizing;

use crate::{device::DevicePublicKey, password::ExportKey};

/// Follows from the secret of a passkey, and takes the place of what follows from a password. A passkey tells the same
/// secret wherever it is asked, so this makes it a different one for each hub.
pub fn export_key(secret: &[u8], hub: &HubKey) -> ExportKey {
    Zeroizing::new(derive(b"private home hub passkey v1", secret, &hub.0).to_vec())
}

/// What a passkey signs for a browser that no hub has asked. It only fits this browser and this moment.
pub fn challenge(device: &DevicePublicKey, at: Timestamp) -> [u8; 32] {
    let at = at.as_millisecond().to_be_bytes();
    sha256(&[b"private home hub browser sign-in v1".as_slice(), device.as_bytes(), &at].concat())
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
