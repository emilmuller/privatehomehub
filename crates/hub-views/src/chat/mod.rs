//! A chat between people, as each of them sees it.
//!
//! [`rows`] turns it into the lines on the screen. [`last_words`] and [`in_short`] say what was written last, for a list
//! of chats. [`silence`] says who can't be reached, and [`assistants`] and [`requests`] who else reads along. [`old_rows`] does the same for a chat from
//! another app.

mod assistants;
mod deeds;
mod found;
mod old;
mod people;
mod rows;

pub use assistants::{
    Assistant, BETWEEN_HOMES, Request, Whose, about_assistant, all_called, asked, assistants, assistants_to_choose,
    called, homes_of, is_there_from_the_start, label, other_homes, readers, requests, who_reads,
};
pub use deeds::{Deed, LEAVE, MUTE, Quiet, deeds, has_own_title, muted_until};
pub use found::{Mention, address_of, direct, find_chat, find_said, has_member, newest, title_of_news};
pub use old::{OldRow, old_rows};
pub use people::{Writer, cut_off, first_name, locked, names_in, others, silence};
pub use rows::{
    QUICK, Row, SAME_BREATH, Said, call_in_words, find, in_short, is_same_day, last_words, rows, same_memos, speaker,
    writer_of,
};

#[cfg(test)]
pub(crate) mod tests {
    use hub_messenger::{Address, Body, ChatKind, ChatView, Delivery, Emblem, MemberRole, MemberView, Message, Reach};
    use hub_protocol::HubKey;
    use jiff::{Timestamp, ZonedDateTime};
    use uuid::Uuid;

    pub fn key(number: u8) -> HubKey {
        HubKey([number; 32])
    }

    /// Somebody of the first home.
    pub fn address(number: u128) -> Address {
        Address { home: key(0), account: Uuid::from_u128(number) }
    }

    /// A group of Bob, who looks at it, and Alice.
    pub fn chat(messages: Vec<Message>) -> ChatView {
        let member = |number| MemberView {
            address: address(number),
            person: None,
            name: String::new(),
            role: MemberRole::Admin,
            home: None,
            reach: Reach::Here,
            is_me: number == 0,
            read: 0,
            identity: hub_protocol::chats::PublicIdentity { signing: vec![].into(), sealing: vec![].into() },
        };
        ChatView {
            id: Uuid::nil(),
            kind: ChatKind::Group,
            title: String::new(),
            group: None,
            guest_of: None,
            emblem: Emblem::Members,
            members: vec![member(1), member(0)],
            homes: vec![],
            link: None,
            messages: messages.into(),
            forgotten: vec![],
            ai_models: Default::default(),
            growing: vec![],
            unread: 0,
            read: 0,
            options: Default::default(),
            gone: false,
            is_new: false,
            has_other_rules: false,
            keeper: address(0).home,
            waits_for: None,
            locked: None,
            at: Timestamp::UNIX_EPOCH,
        }
    }

    /// Something by Bob or Alice, on a day and a time in December, such as `24T20:00`.
    pub fn message(number: i64, from: u128, at: &str, body: Body) -> Message {
        Message {
            id: Uuid::from_u128(number as u128),
            number: Some(number),
            at: format!("2026-12-{at}[Europe/Oslo]").parse::<ZonedDateTime>().unwrap().timestamp(),
            from: address(from),
            person: None,
            name: ["Bob Berg", "Alice Berg"][from as usize].into(),
            is_mine: from == 0,
            home: None,
            is_ai: false,
            again: false,
            body,
        }
    }

    pub fn text(words: &str) -> Body {
        Body::Text {
            text: words.into(),
            edited: false,
            answers: None,
            files: vec![],
            answer: None,
            reactions: vec![],
            poll: None,
            kept: vec![],
            heard: vec![],
            unknown: vec![],
            delivery: Delivery::Read,
        }
    }
}
