//! Random secrets and the hashes the hub stores instead of them.

use data_encoding::BASE64URL_NOPAD;
pub(crate) use hub_primitives::sha256;

/// Fills an array with random bytes from the operating system.
pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    hub_primitives::random(&mut bytes);
    bytes
}

/// A new secret with 256 bits of randomness, as text.
pub fn new_secret() -> String {
    BASE64URL_NOPAD.encode(&random_bytes::<32>())
}

/// Letters and digits that nobody mixes up when reading them from a screen.
pub(crate) const CLEAR: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";

/// Random text in groups of four that is easy to type, with 5 bits per letter.
fn groups<const N: usize>() -> String {
    let letters = random_bytes::<N>().map(|byte| char::from(CLEAR[usize::from(byte % 32)]));
    letters.chunks(4).map(|group| group.iter().collect::<String>()).collect::<Vec<_>>().join("-")
}

/// A password for one app, such as `k7qp-m3xw-...`, with 100 bits of randomness.
pub fn new_password() -> String {
    groups::<20>()
}

/// A code to type from one screen into another within minutes, with 40 bits of randomness.
pub fn new_code() -> String {
    groups::<8>()
}

/// Something from [`new_password`] or [`new_code`] without what people change when they type it.
pub fn tidy_password(typed: &str) -> String {
    typed.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect()
}

/// What the hub stores for a secret it made up. The secrets are random, so a plain hash cannot be reversed.
pub fn hash_secret(secret: &str) -> [u8; 32] {
    sha256(secret.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_survive_being_typed() {
        let password = new_password();
        assert_eq!((password.len(), new_code().len()), (24, 9));
        assert_eq!(
            tidy_password(&format!(" {} ", password.to_uppercase().replace('-', " "))),
            password.replace('-', "")
        );
    }
}
