//! Who is in a chat, and whom the hub can reach right now.

use std::collections::BTreeSet;

use hub_messenger::{ChatView, MemberRole, MemberView, Reach};
use hub_words::listed;
use uuid::Uuid;

/// Somebody who writes right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Writer {
    pub person: Option<Uuid>,
    pub name: String,
    /// What their home is called, if it is another one.
    pub home: Option<String>,
    pub is_ai: bool,
}

impl From<&MemberView> for Writer {
    fn from(member: &MemberView) -> Self {
        Self {
            person: member.person,
            name: member.name.clone(),
            home: member.home.clone(),
            is_ai: member.role == MemberRole::Ai,
        }
    }
}

/// Everybody but the one who looks and the AIs.
pub fn others(chat: &ChatView) -> impl Iterator<Item = &MemberView> {
    chat.members.iter().filter(|member| !member.is_me && member.role != MemberRole::Ai)
}

/// Those in a chat whose faces can stand for it.
pub fn names_in(chat: &ChatView) -> Vec<(String, Option<Uuid>)> {
    others(chat).map(|member| (member.name.clone(), member.person)).collect()
}

pub fn first_name(name: &str) -> &str {
    name.split_whitespace().next().unwrap_or(name)
}

/// Whose home the hub cannot reach any more, if nobody else is left to talk to.
pub fn cut_off(chat: &ChatView) -> Option<&MemberView> {
    let mut others = others(chat).peekable();
    let first = *others.peek()?;
    others.all(|member| member.reach == Reach::Cut).then_some(first)
}

/// What a child reads instead of new messages, for as long as it has no permission for a chat.
pub fn locked(chat: &ChatView) -> Option<String> {
    chat.locked.as_ref().map(|_| {
        "Waiting for permission to chat with everyone in here. Your messages will be sent when the people who manage \
         your account allow it."
            .into()
    })
}

/// What to know about homes that do not answer, in a few words.
pub fn silence(chat: &ChatView) -> Option<String> {
    if chat.locked.is_some() {
        return None;
    }
    if let Some(home) = &chat.waits_for {
        return Some(format!("{home} is offline. Your messages will be sent when it's back online."));
    }
    let away = others(chat).filter(|member| member.reach == Reach::Away).filter_map(|member| member.home.as_deref());
    let away: Vec<&str> = away.collect::<BTreeSet<_>>().into_iter().collect();
    let are = match away.len() {
        0 => return None,
        1 => "is",
        _ => "are",
    };
    Some(format!("{} {are} offline. Messages will be delivered later.", listed(&away)))
}
