//! Finds chats and people in what the messenger knows.

use std::ops::Range;

use hub_messenger::{Address, Body, ChatKind, ChatView, MemberRole, Message, View};
use hub_written::in_words;
use jiff::Timestamp;
use uuid::Uuid;

use super::{others, speaker, writer_of};
use crate::called::Typed;

/// Something that was said in a chat, found by its words.
#[derive(Debug, Clone, PartialEq)]
pub struct Mention {
    pub message: Uuid,
    pub at: Timestamp,
    /// Who said what, from shortly before the words that were looked for.
    pub text: String,
    /// Where those words are in the text.
    pub marks: Vec<Range<usize>>,
    /// See [`FoundIn::good`](crate::called::FoundIn).
    pub good: f32,
}

/// What was said with all of the words that matter, the newest first.
pub fn find_said<'a>(chat: &'a ChatView, typed: &'a Typed) -> impl Iterator<Item = Mention> + 'a {
    chat.messages.iter().rev().filter_map(|message| {
        let said = all_words(message)?;
        let found = typed.found_in(&said)?;
        let first = found.places.first()?.start;
        let words = said.match_indices(' ').map(|(space, _)| space + 1);
        let from = words.take_while(|at| at + BEFORE <= first).last().unwrap_or(0);
        let start = speaker(message, chat).map(|speaker| format!("{speaker}: ")).unwrap_or_default();
        let start = start + if from > 0 { "…" } else { "" };
        let marks = found.places.iter().map(|at| at.start - from + start.len()..at.end - from + start.len()).collect();
        let text = format!("{start}{}", &said[from..]);
        Some(Mention { message: message.id, at: message.at, text, marks, good: found.good })
    })
}

/// At least so much stands before what was looked for, so that it is in view and says something.
const BEFORE: usize = 14;

/// Everything that can be read or heard in a message, on one line.
fn all_words(message: &Message) -> Option<String> {
    let Body::Text { text, files, poll, heard, .. } = &message.body else { return None };
    let options = poll.iter().flat_map(|poll| poll.options.iter().map(|(option, _)| option.clone()));
    let names = files.iter().filter(|file| !file.is_voice()).map(|file| file.name.clone());
    let heard = heard.iter().map(|(_, words)| format!("🎤 {words}"));
    let parts = std::iter::once(in_words(text)).chain(options).chain(heard).chain(names);
    Some(parts.filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · "))
}

/// How well somebody typed the name of a chat, see [`Typed::found_in_name`]. Two people have a chat by the name of the
/// other one.
pub fn find_chat(chat: &ChatView, typed: &Typed) -> Option<f32> {
    typed.found_in_name(&chat.title)
}

/// Whether somebody in the chat is called like that.
pub fn has_member(chat: &ChatView, typed: &Typed) -> bool {
    let people = chat.members.iter().filter(|member| member.role != MemberRole::Ai && !member.is_me);
    people.map(|member| &member.name).any(|name| typed.found_in_name(name).is_some())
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::tests::{chat, message, text};

    #[test]
    fn what_was_said_is_found_by_its_words() {
        let mut chat = chat(vec![
            message(1, 1, "20T10:00", text("Who brings the cake on Tuesday?")),
            message(2, 0, "20T10:05", text("Perfect! After work I'll **order** the cake")),
            message(3, 1, "20T10:06", text("Thank you")),
        ]);
        chat.title = "Rose's birthday".into();
        let found = |typed: &str| {
            let typed = Typed::new(typed);
            let found = find_said(&chat, &typed);
            found
                .map(|said| (said.text.clone(), said.marks.iter().map(|at| said.text[at.clone()].into()).collect()))
                .collect::<Vec<(String, Vec<String>)>>()
        };
        let said = |text: &str, marks: &[&str]| (text.into(), marks.iter().map(|mark| mark.to_string()).collect());
        let both = [said("You: …I'll order the cake", &["cake"]), said("Who brings the cake on Tuesday?", &["cake"])];
        assert_eq!(found("cake"), both);
        assert_eq!(found("the cake order"), [said("You: …After work I'll order the cake", &["order", "cake"])]);
        assert_eq!(found("cookies"), []);
        assert!(find_chat(&chat, &Typed::new("birthday")).is_some());
        assert!(find_chat(&chat, &Typed::new("cake")).is_none());
    }
}
