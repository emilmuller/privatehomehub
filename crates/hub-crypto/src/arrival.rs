//! How a computer becomes one of somebody's without a password or a link.
//!
//! The computer finds a hub on the network and shows a code of six digits. Its owner types it into an app where they are
//! signed in. The code follows from the key of the hub that the computer talks to, from the key of the computer, and from
//! a random number of each side. So it is only right if nobody stands between the two, pretending to be the hub or the
//! computer.
//!
//! Six digits alone could be tried out within a moment. That is why the computer says at the very beginning, before it
//! has seen anything, what its number is going to be, in a form that does not give it away. The app chooses its number
//! after that, and the computer shows its own after that. Whoever stands in between has had to choose before they could
//! calculate, and is right once in a million times.

use data_encoding::BASE64URL_NOPAD;
use hub_protocol::HubKey;

use crate::{
    device::DevicePublicKey,
    secret::{random_bytes, sha256},
};

/// The random number of one side.
pub type Number = [u8; 32];

pub fn new_number() -> Number {
    random_bytes()
}

/// Binds the computer to its number without telling it.
pub fn promise(computer: &DevicePublicKey, number: &Number) -> [u8; 32] {
    hash("promise", &[computer.as_bytes(), number])
}

/// What the computer shows, and what the app expects to be typed.
pub fn code(hub: &HubKey, computer: &DevicePublicKey, of_the_computer: &Number, of_the_app: &Number) -> String {
    let hash = hash("code", &[&hub.0, computer.as_bytes(), of_the_computer, of_the_app]);
    let number = u64::from_be_bytes(hash[..8].try_into().expect("8 bytes"));
    let digits = format!("{:06}", number % 1_000_000);
    format!("{} {}", &digits[..3], &digits[3..])
}

/// Whether somebody has typed this code, however they write it.
pub fn is_code(code: &str, typed: &str) -> bool {
    let digits = |text: &str| text.chars().filter(char::is_ascii_digit).collect::<String>();
    !digits(typed).is_empty() && digits(code) == digits(typed)
}

fn hash(what: &str, parts: &[&[u8]]) -> [u8; 32] {
    // Text, so that no part can look like the end of another one.
    let parts = parts.iter().map(|part| BASE64URL_NOPAD.encode(part)).collect::<Vec<_>>().join(".");
    sha256(format!("private home hub arrival v1 {what}.{parts}").as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::DeviceKey;

    #[test]
    fn both_sides_see_the_same_code_only_without_somebody_in_between() {
        let (hub, computer) = (HubKey([1; 32]), DeviceKey::generate().public_key());
        let (theirs, ours) = (new_number(), new_number());
        let shown = code(&hub, &computer, &theirs, &ours);
        assert_eq!(shown.len(), 7);
        assert_eq!(shown, code(&hub, &computer, &theirs, &ours));
        assert!(is_code(&shown, &shown.replace(' ', "")) && !is_code(&shown, ""));
        // Another hub in the middle, or another computer. Once in a million times it is the same by chance.
        let other = DeviceKey::generate().public_key();
        let wrong = [code(&HubKey([2; 32]), &computer, &theirs, &ours), code(&hub, &other, &theirs, &ours)];
        assert!(wrong.iter().any(|wrong| !is_code(&shown, wrong)));
        assert_ne!(promise(&computer, &theirs), promise(&computer, &ours));
        assert_ne!(promise(&computer, &theirs), promise(&other, &theirs));
    }
}
