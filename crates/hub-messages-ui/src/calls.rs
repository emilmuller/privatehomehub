//! What chats need from calls, and from the microphone and the speakers that calls use.

pub use hub_calls_ui::{Calls, MeetingLink, call, can_call, can_meet, going, green, meet, voice};

/// Whether somebody can record a voice message.
pub const CAN_RECORD: bool = true;
