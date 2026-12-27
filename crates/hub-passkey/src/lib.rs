//! Asks whatever keeps somebody's passkeys: Windows Hello, a phone nearby or a security key. A page asks its
//! [`browser`] for that.
//!
//! This is only the conversation with the system, which shows its own windows for it. What a hub makes of the answers is
//! in `hub-server`, and why all of this works without a website in `hub_protocol::passkeys`.

#[cfg(target_family = "wasm")]
pub mod browser;
#[cfg(feature = "pretend")]
pub mod pretend;
#[cfg(windows)]
mod windows;

use std::sync::Arc;

use zeroize::Zeroizing;

/// What a new passkey is for.
pub struct New<'a> {
    pub rp_id: &'a str,
    pub rp_name: &'a str,
    pub user: &'a [u8],
    pub username: &'a str,
    pub name: &'a str,
    /// What the passkey signs, as JSON.
    pub client_data: &'a [u8],
    /// Passkeys of the same person. Whatever keeps one of these does not get another.
    pub known: &'a [Vec<u8>],
    pub secret_for: &'a [u8],
}

pub struct Created {
    pub credential_id: Vec<u8>,
    pub attestation: Vec<u8>,
    pub kept_by: KeptBy,
    /// Some only tell their secret when somebody signs in, see [`Ask`].
    pub secret: Option<Secret>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeptBy {
    ThisComputer,
    Phone,
    SecurityKey,
}

pub struct Ask<'a> {
    pub rp_id: &'a str,
    pub client_data: &'a [u8],
    /// Only these. If there are none, the person picks from all they have for this app.
    pub only: &'a [Vec<u8>],
    /// Only a phone or a security key, because those on this computer are of other people.
    pub is_elsewhere: bool,
    /// Websites only want to know who it is.
    pub secret_for: Option<&'a [u8]>,
    pub verifies: Verifies,
}

/// Whether they have to show that it is them, such as with their finger or a PIN.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Verifies {
    #[default]
    Required,
    Preferred,
    Discouraged,
}

pub struct Answer {
    pub credential_id: Vec<u8>,
    /// Whose it is. Missing if the question named the passkey, since whoever asks knows it then.
    pub user: Option<Vec<u8>>,
    pub authenticator_data: Vec<u8>,
    pub signature: Vec<u8>,
    pub secret: Option<Secret>,
}

/// One that is on this very computer.
pub struct Kept {
    pub credential_id: Vec<u8>,
    pub user: Vec<u8>,
}

/// The same every time for the same passkey and the same question, and nobody else can work it out.
pub type Secret = Zeroizing<Vec<u8>>;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// They closed the window of the system, or let it wait for too long.
    #[error("cancelled")]
    Cancelled,
    #[error("this person has a passkey there already")]
    AlreadyThere,
    /// It could sign somebody in, but not open what is encrypted for them.
    #[error("this passkey cannot work out secrets")]
    NoSecret,
    #[error("{0}")]
    Failed(String),
}

/// Whatever keeps passkeys. Both questions wait for the person, so they do not belong on a thread that others need.
pub trait Authenticator: Send + Sync {
    fn create(&self, new: &New<'_>) -> Result<Created, Error>;
    fn ask(&self, ask: &Ask<'_>) -> Result<Answer, Error>;
    /// Those on this very computer, without a question to the person. `None` if the system does not say.
    fn kept(&self, rp_id: &str) -> Option<Vec<Kept>>;
    /// Takes one away that nobody needs any more, if it is kept on this very computer.
    fn forget(&self, credential_id: &[u8]);
}

/// What the system offers. Nothing where it has no passkeys for apps like this one.
///
/// `window` is the one that the questions belong to, in the words of the system: an `HWND` on Windows.
#[cfg_attr(not(windows), expect(unused_variables))]
pub fn of_the_system(window: isize) -> Option<Arc<dyn Authenticator>> {
    #[cfg(windows)]
    return windows::WindowsPasskeys::new(window).map(|passkeys| Arc::new(passkeys) as _);
    #[cfg(not(windows))]
    None
}
