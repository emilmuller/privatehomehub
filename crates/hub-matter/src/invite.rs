//! Lets another home add a device that belongs to this one, such as the app of a phone maker. The device gets a new code
//! that is only good for a few minutes, and obeys both homes afterwards.

use std::time::Duration;

use rs_matter::{
    crypto::Crypto,
    pairing::{
        BasicCommData, DiscoveryCapabilities, Spake2pVerifierStr,
        qr::{CommFlowType, QrPayload, no_optional_data},
    },
    sc::pase::spake2p::Spake2P,
};

use crate::{
    MatterError, Value,
    controller::{Device, Home},
    talk::Command,
};

const WINDOW: u32 = 0x3C;
/// Matter allows 3 to 15 minutes.
pub(crate) const OPEN_FOR: Duration = Duration::from_secs(15 * 60);
/// How much work each guess of the code is.
const ROUNDS: u32 = 10_000;

/// A code with which another home can add a device.
#[derive(Clone, PartialEq, Eq)]
pub struct Invitation {
    /// For a QR code.
    pub qr: String,
    /// For whoever can't scan it, such as `3497-011-2332`.
    pub digits: String,
    /// How long it is good for.
    pub lasts: Duration,
}

impl std::fmt::Debug for Invitation {
    /// Without the code, so that it doesn't end up in a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Invitation").field("lasts", &self.lasts).finish_non_exhaustive()
    }
}

/// From 0 to one less than `most`.
fn random(most: u32) -> u32 {
    let mut bytes = [0; 8];
    hub_primitives::random(&mut bytes);
    // Far more numbers than `most`, so each one is as likely as the others.
    u32::try_from(u64::from_le_bytes(bytes) % u64::from(most)).unwrap_or(0)
}

/// A passcode, and a number by which whoever has the code finds the device.
pub(crate) fn new_code() -> (u32, u16) {
    let mark = random(1 << 12) as u16;
    loop {
        let passcode = 1 + random(99_999_998);
        // The easy ones aren't allowed.
        if passcode % 11_111_111 != 0 && ![12_345_678, 87_654_321].contains(&passcode) {
            return (passcode, mark);
        }
    }
}

impl<C: Crypto> Home<'_, C> {
    /// `made` are the numbers of the maker and the product, which some apps want to see in the code.
    pub(crate) async fn invite(&self, device: &Device, made: (u16, u16)) -> Result<Invitation, MatterError> {
        let (passcode, mark) = new_code();
        let code = || BasicCommData { password: passcode.to_le_bytes().into(), discriminator: mark };
        let (mut salt, mut proof) = ([0; 32], Spake2pVerifierStr::new());
        hub_primitives::random(&mut salt);
        // The device gets something with which it can check the code, and never the code itself.
        Spake2P::compute_verifier(&self.crypto, code().password.reference(), ROUNDS, &salt, &mut proof)?;
        let open = Command {
            endpoint: 0,
            cluster: WINDOW,
            command: 0,
            fields: Value::Struct(vec![
                (0, Value::Uint(OPEN_FOR.as_secs())),
                (1, Value::Bytes(proof.access().to_vec())),
                (2, Value::Uint(mark.into())),
                (3, Value::Uint(ROUNDS.into())),
                (4, Value::Bytes(salt.to_vec())),
            ]),
            is_timed: true,
        };
        self.command(device, &open).await?;
        let digits = code().compute_pretty_pairing_code().to_string();
        let way = DiscoveryCapabilities::IP;
        let payload = QrPayload::new(way, CommFlowType::Standard, code(), made.0, made.1, "", no_optional_data);
        let qr = payload.emit_chars().collect::<Result<String, _>>()?;
        Ok(Invitation { qr, digits, lasts: OPEN_FOR })
    }
}
