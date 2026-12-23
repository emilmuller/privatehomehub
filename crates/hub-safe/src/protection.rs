//! What the system offers to protect the key of the safe.
//!
//! On Windows this is the Data Protection API. What it protects opens only for the same user on the same computer, also
//! when nobody has signed in on the screen yet. The Credential Manager would keep it there, too, but without any
//! advantage, and it has no place in a snapshot.
//!
//! The keychain of macOS and the credentials of systemd belong here as well once somebody can try them.

pub use system::{open, protect};

/// The only place in the hub that calls the system directly, because there is no maintained crate for it.
#[cfg(windows)]
#[allow(unsafe_code)]
mod system {
    use std::{io, ptr, slice};

    use windows::{
        Win32::{
            Foundation::{HLOCAL, LocalFree},
            Security::Cryptography::{
                CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
            },
        },
        core::PCWSTR,
    };
    use zeroize::{Zeroize, Zeroizing};

    /// Keeps other programs from opening it by accident. It is no secret.
    const PURPOSE: &[u8] = b"private-home-hub 2026 key of the safe";

    pub fn protect(key: &[u8]) -> io::Result<Vec<u8>> {
        let (key, purpose, mut out) = (blob(key)?, blob(PURPOSE)?, empty());
        // SAFETY: both blobs point to slices that live until after the call, and Windows only reads them. It fills `out`.
        unsafe {
            CryptProtectData(&key, PCWSTR::null(), Some(&purpose), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)?;
        }
        Ok(taken(out).to_vec())
    }

    pub fn open(protected: &[u8]) -> io::Result<Zeroizing<Vec<u8>>> {
        let (protected, purpose, mut out) = (blob(protected)?, blob(PURPOSE)?, empty());
        // SAFETY: as in `protect`.
        unsafe {
            CryptUnprotectData(&protected, None, Some(&purpose), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)?;
        }
        Ok(taken(out))
    }

    fn blob(bytes: &[u8]) -> io::Result<CRYPT_INTEGER_BLOB> {
        let length = bytes.len().try_into().map_err(|_| io::Error::other("it is too long"))?;
        Ok(CRYPT_INTEGER_BLOB { cbData: length, pbData: bytes.as_ptr().cast_mut() })
    }

    fn empty() -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB { cbData: 0, pbData: ptr::null_mut() }
    }

    /// Copies what Windows has given us and leaves nothing of it behind.
    fn taken(out: CRYPT_INTEGER_BLOB) -> Zeroizing<Vec<u8>> {
        if out.pbData.is_null() {
            return Zeroizing::default();
        }
        // SAFETY: after a call that worked, `out` is a block of this length that belongs to us and has to be given back
        // with `LocalFree`. Nothing refers to it afterwards.
        unsafe {
            let bytes = slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
            let copy = Zeroizing::new(bytes.to_vec());
            bytes.zeroize();
            LocalFree(Some(HLOCAL(out.pbData.cast())));
            copy
        }
    }
}

#[cfg(not(windows))]
mod system {
    use std::io;

    use zeroize::Zeroizing;

    const NOTHING: &str = "the hub does not use the protection of this system yet";

    pub fn protect(_: &[u8]) -> io::Result<Vec<u8>> {
        Err(io::Error::other(NOTHING))
    }

    pub fn open(_: &[u8]) -> io::Result<Zeroizing<Vec<u8>>> {
        Err(io::Error::other(NOTHING))
    }
}
