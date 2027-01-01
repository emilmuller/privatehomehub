//! One device's part in end-to-end encrypted chats. The hub's part is `hub-messages`, which passes on what this seals.
//!
//! - [`Messenger`] is what an app uses: it shows [`View`]s, takes what the person does, and keeps up with the hub.
//! - `core` is everything the device knows. It never touches the network.
//! - `group` is the encryption between devices, `envelope` the one between people, `identity` who they are.
//! - `state` is what everybody in a chat agrees on, and who may change it.
//! - `whereabouts` is about people who share where they are.
//! - `signals` is about what only matters now, such as that somebody calls.
//! - `store` is the file in which a device remembers all this.
//!
//! An app reaches the hub over the network and the hub's own AI does not have to, so both bring their own [`Post`].

mod content;
mod core;
mod envelope;
mod group;
mod growing;
mod identity;
mod messenger;
mod person;
pub mod pieces;
mod post;
mod signals;
mod state;
mod store;
mod view;
mod whereabouts;

pub use content::{
    AiMark, AiModels, Attachment, CallEnd, Content, Event, LONGEST_OPTION, MOST_OPTIONS, Poll, Preview, Text,
};
pub use core::Wish;
pub use identity::{Address, safety_number};
pub use messenger::Messenger;
pub use person::{open_as, seal_for};
pub use post::{Post, PostError};
pub use signals::Heard;
pub use state::{AskedAi, ChatKind, Emblem, MeetingLink, MemberRole, Photo};
pub use view::{
    Body, ChatView, Delivery, GroupView, HomeAi, HomeView, Kept, MemberView, Message, PollView, Quote, Reach, View,
};
pub use whereabouts::{ForAi, Position, Share, Sharing};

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
    /// Somebody changed the chat who may not do that. The hub cannot know, so it stays like that until somebody who may
    /// changes it back.
    #[error("refused {why}")]
    NotAllowed { why: &'static str, by: Address, changed: jiff::Timestamp },
    /// [`state::ChatState::needs`] something that this version does not know.
    #[error("the chat has rules of a newer version")]
    OtherRules,
    #[error("the encryption failed: {0}")]
    Encryption(String),
    #[error("lost track of the chat")]
    StartOver,
    #[error("the file with the chats: {0}")]
    Store(String),
}
