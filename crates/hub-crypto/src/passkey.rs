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
