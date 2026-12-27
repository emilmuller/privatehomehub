//! Getting back into an account without its password, with a recovery code.
//!
//! Somebody makes one in advance and keeps it on paper, or gets one from a contact whom they chose for this. Either way
//! the hub only holds the account key locked: with what follows from the code, or with the [`Share`] of the contact,
//! which the contact in turn locks with the code. So neither the hub nor the contact has all it takes.

use std::fmt;

use argon2::{Algorithm, Argon2, Params, Version};
use data_encoding::BASE64URL_NOPAD;
use hub_primitives::{derive, sha256};
use hub_protocol::HubKey;
use zeroize::Zeroizing;

use crate::{
    account::AccountKey,
    locker::{Locker, OpenError},
    secret::{CLEAR, random_bytes, tidy_password},
};

/// Whoever has the data of the hub could try codes until one fits. This makes each try cost 64 MiB of memory and a good
/// part of a second.
const MEMORY: u32 = 64 * 1024;
const PASSES: u32 = 3;

const PURPOSE: &[u8] = b"private home hub recovery v1";
const SHARE: &[u8] = b"private home hub recovery share v1";

/// Letters in a code that somebody keeps, with 115 bits of randomness.
const KEPT: usize = 24;
/// Letters in one that somebody reads out to somebody else, with 55 bits. It only has to last for some days.
const TOLD: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("this is not a recovery code")]
pub struct NotACode;

/// What follows from a recovery code.
pub struct Recovery {
    proof: String,
    locker: Locker,
}

impl Recovery {
    /// A code to print and to keep.
    pub fn new(hub: &HubKey) -> (String, Self) {
        Self::with(new_code::<KEPT>(), hub)
    }

    /// A code to tell somebody.
    pub fn new_to_tell(hub: &HubKey) -> (String, Self) {
        Self::with(new_code::<TOLD>(), hub)
    }

    fn with(code: String, hub: &HubKey) -> (String, Self) {
        let recovery = Self::stretch(&tidy(&code), hub);
        (code, recovery)
    }

    /// Takes a good part of a second, unless there is a typing mistake in the code.
    pub fn of(code: &str, hub: &HubKey) -> Result<Self, NotACode> {
        if is_code(code) { Ok(Self::stretch(&tidy(code), hub)) } else { Err(NotACode) }
    }

    fn stretch(code: &str, hub: &HubKey) -> Self {
        let params = Params::new(MEMORY, PASSES, 1, Some(32)).expect("the parameters are valid");
        let mut stretched = Zeroizing::new([0; 32]);
        // Whoever prepares for one hub is no further with another, and a hub that pretends to be ours learns nothing that
        // ours would accept.
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(code.as_bytes(), &derive(PURPOSE, &hub.0, b"salt")[..], &mut *stretched)
            .expect("the lengths are valid");
        let proof = BASE64URL_NOPAD.encode(&derive(PURPOSE, &*stretched, b"proof")[..]);
        Self { proof, locker: Locker::new(&derive(PURPOSE, &*stretched, b"key")) }
    }

    /// Shows the hub that somebody has the code. It says nothing about the code itself or what it opens.
    pub fn proof(&self) -> &str {
        &self.proof
    }

    pub fn lock(&self, key: &AccountKey) -> Vec<u8> {
        self.locker.seal(PURPOSE, key.as_bytes())
    }

    pub fn unlock(&self, locked: &[u8]) -> Result<AccountKey, OpenError> {
        let key = Zeroizing::new(self.locker.open(PURPOSE, locked)?);
        AccountKey::from_bytes(&key).map_err(|_| OpenError)
    }

    /// Hands what a contact has over to whoever has the code.
    pub fn lock_share(&self, share: &Share) -> Vec<u8> {
        self.locker.seal(SHARE, share.as_bytes())
    }

    pub fn unlock_share(&self, locked: &[u8]) -> Result<Share, OpenError> {
        Share::from_bytes(&Zeroizing::new(self.locker.open(SHARE, locked)?))
    }
}

/// What somebody gives a contact who can help them back in. It opens a copy of their account key, and the hub, which has
/// that copy, does not hand it to the contact.
pub struct Share(Zeroizing<[u8; 32]>);

impl Share {
    pub fn generate() -> Self {
        Self(Zeroizing::new(random_bytes()))
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, OpenError> {
        bytes.try_into().map(|bytes| Self(Zeroizing::new(bytes))).map_err(|_| OpenError)
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0[..]
    }

    fn locker(&self) -> Locker {
        Locker::new(&derive(SHARE, &self.0[..], b"key"))
    }

    pub fn lock(&self, key: &AccountKey) -> Vec<u8> {
        self.locker().seal(SHARE, key.as_bytes())
    }

    pub fn unlock(&self, locked: &[u8]) -> Result<AccountKey, OpenError> {
        let key = Zeroizing::new(self.locker().open(SHARE, locked)?);
        AccountKey::from_bytes(&key).map_err(|_| OpenError)
    }
}

impl fmt::Debug for Share {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Share(..)")
    }
}

/// The letters of a code without what people change when they type it from paper. There is no `l` and no `1` in a code, so
/// both can only be an `I`.
fn tidy(typed: &str) -> String {
    tidy_password(typed).replace(['l', '1'], "i")
}

/// Whether this can be a recovery code. It may still be one for something else.
pub fn is_code(typed: &str) -> bool {
    let code = tidy(typed);
    let parts = code.split_at_checked(code.len().saturating_sub(1));
    [KEPT, TOLD].contains(&code.len()) && parts.is_some_and(|(letters, check)| check == String::from(check_of(letters)))
}

/// Groups of four letters. The last letter follows from the others.
fn new_code<const N: usize>() -> String {
    let random = random_bytes::<N>();
    let mut letters: String = random[1..].iter().map(|byte| letter(*byte)).collect();
    letters.push(check_of(&letters));
    // Capital letters are easier to tell apart in handwriting.
    letters.to_uppercase().as_bytes().chunks(4).map(String::from_utf8_lossy).collect::<Vec<_>>().join("-")
}

fn letter(number: u8) -> char {
    char::from(CLEAR[usize::from(number % 32)])
}

/// Notices nearly every typing mistake.
fn check_of(letters: &str) -> char {
    letter(sha256(letters.as_bytes())[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    const HUB: HubKey = HubKey([7; 32]);

    #[test]
    fn whoever_has_the_code_gets_the_key_back() {
        let key = AccountKey::generate();
        for (code, made) in [Recovery::new(&HUB), Recovery::new_to_tell(&HUB)] {
            let typed = Recovery::of(&format!(" {} ", code.to_lowercase().replace('-', " ")), &HUB).unwrap();
            assert_eq!(typed.proof(), made.proof());
            assert_eq!(typed.unlock(&made.lock(&key)).as_ref(), Ok(&key));
            assert_ne!(Recovery::of(&code, &HubKey([8; 32])).unwrap().proof(), made.proof());
            assert!(is_code(&code.replace('I', "1")) && is_code(&code.replace('I', "l")));
        }
        assert_eq!(Recovery::new(&HUB).0.len(), 29);
        assert_eq!(Recovery::new_to_tell(&HUB).0.len(), 14);
    }

    #[test]
    fn it_takes_the_share_and_the_copy_of_the_hub() {
        let (key, share) = (AccountKey::generate(), Share::generate());
        let copy = share.lock(&key);
        let (_, recovery) = Recovery::new_to_tell(&HUB);
        let handed_over = recovery.lock_share(&share);
        assert_eq!(recovery.unlock_share(&handed_over).unwrap().unlock(&copy).as_ref(), Ok(&key));
        assert_eq!(recovery.unlock(&copy), Err(OpenError));
        assert_eq!(recovery.unlock(&handed_over), Err(OpenError));
        assert_eq!(Share::generate().unlock(&copy), Err(OpenError));
    }

    #[test]
    fn typing_mistakes_are_noticed() {
        let code = new_code::<KEPT>();
        let noticed = (0..code.len()).filter(|at| code.as_bytes()[*at] != b'-').filter(|at| {
            let other = if &code[*at..=*at] == "7" { "8" } else { "7" };
            Recovery::of(&format!("{}{other}{}", &code[..*at], &code[at + 1..]), &HUB).is_err()
        });
        assert!(noticed.count() >= 20);
        assert!(["", "a", "é", "my password"].iter().all(|text| Recovery::of(text, &HUB).is_err()));
    }
}
