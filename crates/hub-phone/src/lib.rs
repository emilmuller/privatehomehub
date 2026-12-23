//! Everything an app on a phone does, except how it looks.
//!
//! The iPhone app is written in SwiftUI and uses this through code that UniFFI writes for it. It never talks to a hub
//! by itself. An app for Android could use the same.
//!
//! - [`Phone`] finds hubs, lets people in and remembers who uses this phone.
//! - [`Home`] is somebody who is in: their chats, calendar and photos, kept up to date.
//! - [`Watch`] is how a screen follows something. It says how things are now and whenever that changes, until the
//!   screen lets go of it.
//! - [`Keychain`] and [`Surroundings`] are what only the phone itself can do.
//!
//! What the phone showed last is kept on it, so the apps open with something on the screen, also far from home.

mod chats;
mod days;
mod home;
mod kept;
mod notices;
mod phone;
mod photos;
mod running;

pub use chats::*;
pub use days::*;
pub use home::*;
pub use notices::*;
pub use phone::*;
pub use photos::*;
pub use running::Watch;

use hub_client::Error;

uniffi::setup_scaffolding!();

/// Why something did not work.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum Trouble {
    /// No answer. The hub may be off, or the phone is somewhere without a way to it.
    #[error("Your hub cannot be reached right now.")]
    Unreachable,
    #[error("Another computer answered instead of your hub.")]
    NotTheHub,
    #[error("The name or the password is not right.")]
    WrongPassword,
    /// The hub does not know this phone any more, so the person has to sign in again.
    #[error("You have been signed out on this phone.")]
    SignedOut,
    #[error("This is not a link to a hub.")]
    NotALink,
    /// In words for the person.
    #[error("{reason}")]
    Refused { reason: String },
    /// The app and the hub do not fit together, or something on this phone is broken.
    #[error("That did not work. Your app or your hub may need an update.")]
    Broken,
}

impl From<Error> for Trouble {
    fn from(error: Error) -> Self {
        if error.is_signed_out() {
            return Self::SignedOut;
        }
        match error {
            Error::Unreachable => Self::Unreachable,
            Error::NotTheHub => Self::NotTheHub,
            Error::WrongPassword => Self::WrongPassword,
            Error::Refused(problem) => Self::Refused { reason: problem.title },
            Error::Disk(_) | Error::Protocol => {
                tracing::error!("{error}");
                Self::Broken
            }
        }
    }
}

type Result<T> = std::result::Result<T, Trouble>;
