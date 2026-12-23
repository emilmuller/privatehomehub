//! One device's part in end-to-end encrypted chats. The hub's part is `hub-messages`, which passes on what this seals.
//!
//! - [`Messenger`] is what an app uses: it shows [`View`]s, takes what the person does, and keeps up with the hub.
//! - `core` is everything the device knows. It never touches the network.
//! - `group` is the encryption between devices, `envelope` the one between people, `identity` who they are.
//! - `state` is what everybody in a chat agrees on, and who may change it.
//! - [`rows`] turns a chat into the lines people see: who speaks for how long, days, and what happened in between.
//! - [`words`] says what happened, the way people would.
//! - `store` is the file in which a device remembers all this.
//!
//! An app reaches the hub over the network and the hub's own AI does not have to, so both bring their own [`Post`].

mod content;
mod core;
mod envelope;
mod group;
mod identity;
mod messenger;
mod post;
pub mod rows;
mod state;
mod store;
mod view;
pub mod words;

pub use content::{Attachment, Content, Event, Preview, Text};
pub use core::Wish;
pub use identity::{Address, safety_number};
pub use messenger::Messenger;
pub use post::{Post, PostError};
pub use state::{ChatKind, MemberRole};
pub use view::{Body, ChatView, Delivery, MemberView, Message, Quote, View};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the keys of this device do not work")]
    Keys,
    #[error("this device is not in the chat")]
    NotInChat,
    /// The chat knows this person with other keys. Another member has to confirm the new ones.
    #[error("the chat knows you with other keys")]
    OtherIdentity,
    #[error("there is nobody like that")]
    NoSuchContact,
    /// This person never used an app that knows chats.
    #[error("this person cannot be reached yet")]
    NotReachable,
    /// Something no app of ours would send.
    #[error("refused {0}")]
    Forged(&'static str),
    #[error("the encryption failed: {0}")]
    Encryption(String),
    #[error("lost track of the chat")]
    StartOver,
    #[error("the file with the chats: {0}")]
    Store(String),
}
