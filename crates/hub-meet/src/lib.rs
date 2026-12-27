//! Meetings that people without an account can join with a link.
//!
//! Everything about a meeting comes from one secret in the link. It is behind the `#`, which a browser never sends to
//! whoever serves the page. Two keys come from it:
//!
//! - The hub gets the first one. With it, the hub and the browser of a guest talk to each other, and nobody who passes
//!   that on understands it, such as a company that leads people from the internet to the hub.
//! - The hub does not get the second one. Only the guest and the devices in the chat have it. It hides the name of a
//!   guest and the title of the meeting, and proves to each side that the other one has the link. So the hub can keep
//!   somebody out, but cannot invent a guest or let one in who then hears what the family says.
//!
//! The key of the call itself is for one guest at a time, encrypted with a key that their browser made up for this
//! meeting ([`kem`]). Whoever finds the link later cannot open what was said.
//!
//! - [`link`] is the link and its keys, and [`sealed`] encrypts with them.
//! - [`talk`] is what a guest, the hub and the devices tell each other.
//!
//! The hub offers the page as well, so whoever controls the hub could offer another one that gives the secret away. That
//! is why members of the family join with the app.
//!
//! The page does the same in `hub-guests/page`, and `hub-guests/tests/page.rs` compares the two.

pub mod kem;
pub mod link;
pub mod sealed;
pub mod talk;

pub use link::{Keys, Link};

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum MeetError {
    #[error("this is not a meeting link")]
    Link,
    #[error("this cannot be opened with the key")]
    Sealed,
    #[error("this makes no sense")]
    Unknown,
}

pub type Result<T> = std::result::Result<T, MeetError>;
