//! Finds chats and people in what the messenger knows.

use hub_messenger::{Address, Body, ChatKind, ChatView, MemberRole, Message, View};
use hub_protocol::{HubKey, chats::Contact};
use uuid::Uuid;

use super::{in_short, last_words, others, writer_of};

/// Something in a chat with these words in it, which are in small letters. Its name counts too, and then there is
/// nothing more to show than what was said last.
pub fn find_words(chat: &ChatView, words: &str) -> Option<String> {
    let said = chat.messages.iter().rev().find(|message| match &message.body {
        Body::Text { text, files, .. } => {
            text.to_lowercase().contains(words) || files.iter().any(|file| file.name.to_lowercase().contains(words))
        }
        _ => false,
    });
    if let Some(message) = said {
        let text = in_short(message);
        // Begins shortly before what was looked for, so that it is in view.
        let at = text.to_lowercase().find(words).unwrap_or(0);
        let from =
            text.char_indices().map(|(place, _)| place).take_while(|place| *place + 14 <= at).last().unwrap_or(0);
        let start = if from > 0 { "…" } else { "" };
        return Some(format!("{}: {start}{}", writer_of(message), &text[from..]));
    }
    let is_named = chat.title.to_lowercase().contains(words)
        || chat
            .members
            .iter()
            .any(|member| member.role != MemberRole::Ai && !member.is_me && member.name.to_lowercase().contains(words));
    is_named.then(|| last_words(chat).unwrap_or_default())
}

/// The last thing that somebody else said, to notify about.
pub fn newest(chat: &ChatView) -> Option<&Message> {
    let is_said = |message: &&Message| {
        !message.is_mine && !matches!(message.body, Body::Event(_) | Body::AiModels { .. } | Body::TakenBack)
    };
    chat.messages.iter().rfind(is_said)
}

/// What stands above that in a notification.
pub fn title_of_news(chat: &ChatView, news: &Message) -> String {
    let who = writer_of(news);
    match others(chat).count() {
        2.. => format!("{who} · {}", chat.title),
        _ if news.is_ai => who,
        _ => news.name.clone(),
    }
}

/// The chat with nobody but this person.
pub fn direct(view: &View, who: Address) -> Option<Uuid> {
    view.chats.iter().find_map(|chat| {
        let is_theirs = chat.kind == ChatKind::Direct && others(chat).any(|member| member.address == who);
        (is_theirs && !chat.gone).then_some(chat.id)
    })
}

/// Where messages for a person go, if they can get any. `me` is whoever writes.
pub fn address_of(view: &View, me: Option<Address>, person: Uuid) -> Option<Address> {
    let mut contacts = view.contacts.iter();
    let contact = contacts.find(|contact| contact.person == Some(person) && contact.identity.is_some())?;
    (Some(contact.address) != me).then_some(contact.address)
}

/// Somebody who lives in another home, by what this hub knows them by, and their name.
pub type Friend = (Uuid, String);

/// Everybody whom one can write to in other homes, by the name of the home.
pub fn friends(view: &View, me: Address) -> Vec<(String, Vec<Friend>)> {
    let mut homes: Vec<(HubKey, String, Vec<Friend>)> = Vec::new();
    let is_elsewhere = |contact: &&Contact| contact.address.home != me.home && contact.identity.is_some();
    for contact in view.contacts.iter().filter(is_elsewhere) {
        let Some(person) = contact.person else { continue };
        let friend = (person, contact.name.clone());
        match homes.iter_mut().find(|(home, ..)| *home == contact.address.home) {
            Some((.., people)) => people.push(friend),
            None => homes.push((contact.address.home, contact.home.clone(), vec![friend])),
        }
    }
    homes.sort_by_key(|(_, name, _)| name.to_lowercase());
    homes.into_iter().map(|(_, name, people)| (name, people)).collect()
}
