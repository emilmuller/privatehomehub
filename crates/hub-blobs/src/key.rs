use std::{fmt, str::FromStr};

use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::{
    Error, Result,
    seal::{Purpose, open_small, seal_small},
};

/// Letters and digits that cannot be mistaken for each other (no I, L, O or U).
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// What another key is sealed for.
const WRAPPED: Purpose = "key";
const CHECK: usize = 3;
const BYTES: usize = 32 + CHECK;
/// So many characters stand together on paper.
const GROUP: usize = 4;

/// A secret that opens sealed files.
///
/// Every group of files with the same audience has its own key: one for the household,
/// one for each person's private files. Whoever does not hold the key cannot read the
/// files, whatever else goes wrong.
///
/// A key can be printed as a recovery sheet: 14 groups of four characters. The last ones
/// are a checksum, so a typing mistake is noticed right away.
#[derive(Clone, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
pub struct Key([u8; 32]);

impl Key {
    pub fn generate() -> Result<Self> {
        let mut key = [0; 32];
        random(&mut key)?;
        Ok(Self(key))
    }

    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// The raw secret, for a key file on the hub.
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// The printable form, for the recovery sheet. Handle it like a password.
    pub fn reveal(&self) -> Zeroizing<String> {
        let mut bytes = Zeroizing::new([0u8; BYTES]);
        bytes[..32].copy_from_slice(&self.0);
        bytes[32..].copy_from_slice(&self.checksum());

        let mut out = Zeroizing::new(String::with_capacity(70));
        for (i, chunk) in bytes.chunks(5).enumerate() {
            let n = chunk.iter().fold(0u64, |n, b| n << 8 | u64::from(*b));
            for j in 0..8 {
                if j % GROUP == 0 && i + j > 0 {
                    out.push('-');
                }
                out.push(ALPHABET[(n >> (35 - 5 * j)) as usize & 31] as char);
            }
        }
        out
    }

    /// Whether somebody has this key in front of them. The last group is enough for that.
    pub fn ends_with(&self, typed: &str) -> bool {
        let (Ok(own), Ok(typed)) = (digits(&self.reveal()), digits(typed)) else { return false };
        typed.len() >= GROUP && own.ends_with(&typed)
    }

    fn checksum(&self) -> [u8; CHECK] {
        let hash = blake3::derive_key("private-home-hub 2026 recovery key checksum", &self.0);
        [hash[0], hash[1], hash[2]]
    }

    /// A separate key for each sealed file, so no two files ever share one. It is bound to what the file is for.
    pub(crate) fn sealing_key(&self, salt: &[u8; 32], purpose: Purpose) -> Zeroizing<[u8; 32]> {
        let mut hasher = blake3::Hasher::new_derive_key("private-home-hub 2026 sealed file for a purpose");
        hasher.update(&self.0);
        hasher.update(salt);
        hasher.update(purpose.as_bytes());
        Zeroizing::new(*hasher.finalize().as_bytes())
    }

    /// The same for files in the first format.
    pub(crate) fn first_sealing_key(&self, salt: &[u8; 32]) -> Zeroizing<[u8; 32]> {
        let mut hasher = blake3::Hasher::new_derive_key("private-home-hub 2026 sealed file");
        hasher.update(&self.0);
        hasher.update(salt);
        Zeroizing::new(*hasher.finalize().as_bytes())
    }

    /// Locks another key with this one, for example a person's private key with their
    /// recovery sheet. The result is safe to store anywhere.
    pub fn wrap(&self, inner: &Key) -> Result<Vec<u8>> {
        seal_small(self, WRAPPED, &inner.0)
    }

    pub fn unwrap(&self, wrapped: &[u8]) -> Result<Key> {
        let bytes = Zeroizing::new(open_small(self, WRAPPED, wrapped)?);
        Ok(Self(bytes.as_slice().try_into().map_err(|_| Error::Unsealable)?))
    }
}

/// What the characters stand for. Those that somebody mistook for others count as what they look like. Whatever is no letter
/// or digit only stands between them, such as the dashes that a word processor makes longer, or the mark that PowerShell
/// may put in front of what it hands to a program.
fn digits(typed: &str) -> Result<Zeroizing<Vec<u64>>> {
    let mut digits = Zeroizing::new(Vec::with_capacity(BYTES / 5 * 8));
    for c in typed.chars().filter(|c| c.is_alphanumeric()) {
        let c = match c.to_ascii_uppercase() {
            'I' | 'L' => '1',
            'O' => '0',
            c => c,
        };
        let digit = ALPHABET.iter().position(|a| *a as char == c);
        digits.push(digit.ok_or(Error::BadKey("it contains a character that is never used"))? as u64);
    }
    Ok(digits)
}

impl FromStr for Key {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self> {
        let digits = digits(s)?;
        if digits.len() != BYTES / 5 * 8 {
            return Err(Error::BadKey("it has the wrong length"));
        }
        let mut bytes = Zeroizing::new([0u8; BYTES]);
        for (group, out) in digits.chunks(8).zip(bytes.chunks_mut(5)) {
            let n = group.iter().fold(0u64, |n, d| n << 5 | d);
            out.copy_from_slice(&n.to_be_bytes()[3..]);
        }
        let mut key = Self([0; 32]);
        key.0.copy_from_slice(&bytes[..32]);
        if key.checksum() != bytes[32..] {
            return Err(Error::BadKey("there is a typing mistake in it"));
        }
        Ok(key)
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key(hidden)")
    }
}

pub(crate) fn random(out: &mut [u8]) -> Result<()> {
    aws_lc_rs::rand::fill(out).map_err(|_| std::io::Error::other("no secure random numbers available").into())
}

pub(crate) fn random_name() -> Result<String> {
    let mut bytes = [0; 32];
    random(&mut bytes)?;
    Ok(blake3::Hash::from_bytes(bytes).to_hex()[..32].to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printed_key_reads_back() {
        let key = Key::generate().unwrap();
        let text = key.reveal();
        assert_eq!(text.split('-').count(), 14);
        assert!(text.split('-').all(|g| g.len() == 4));
        assert_eq!(text.parse::<Key>().unwrap(), key);
        assert_eq!(text.to_lowercase().replace('-', " ").parse::<Key>().unwrap(), key);
        assert_eq!(format!("\u{feff}“{}”\r\n", text.replace('-', "–")).parse::<Key>().unwrap(), key);
    }

    #[test]
    fn a_wrapped_key_needs_the_right_key() {
        let (sheet, private) = (Key::generate().unwrap(), Key::generate().unwrap());
        let wrapped = sheet.wrap(&private).unwrap();
        assert_eq!(sheet.unwrap(&wrapped).unwrap(), private);
        assert!(private.unwrap(&wrapped).is_err());
    }

    #[test]
    fn typing_mistakes_are_noticed() {
        let text = Key::generate().unwrap().reveal();
        for i in (0..text.len()).filter(|i| text.as_bytes()[*i] != b'-') {
            let other = if &text[i..=i] == "7" { "8" } else { "7" };
            let typo = format!("{}{other}{}", &text[..i], &text[i + 1..]);
            assert!(typo.parse::<Key>().is_err(), "missed a mistake at {i}");
        }
        assert!("ABCD".parse::<Key>().is_err());
    }
}
