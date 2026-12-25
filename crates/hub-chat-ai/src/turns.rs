//! Who goes first when several homes have their AI in a chat.
//!
//! For everything that a person says the AIs have an order, and each of them waits until those before it are done with
//! it. An AI is done as soon as it has marked the message as read, because it does that last: by then it has answered,
//! or has nothing to say. So whoever comes later sees what the others said, and adds something only if it knows better.
//!
//! Nobody hands out the turns. Every AI finds the same order by itself, from what all of them see in the chat. And
//! since each goes through the messages one after the other, there is always one that waits for nobody.

use std::collections::HashSet;

use hub_agent::calls;
use hub_messenger::{Address, Body, ChatView, MemberView, Message, Reach};

use crate::last_number;

/// How far an AI may listen, and whom it waits for before it can go on after that.
#[derive(Debug, PartialEq, Eq)]
pub struct Turn {
    pub until: i64,
    pub waits_for: Vec<Address>,
    /// Whether a person says something up to there.
    pub has_words: bool,
}

/// `given_up` are those that show no sign of life.
pub fn my_turn(chat: &ChatView, me: Address, after: i64, given_up: &HashSet<Address>) -> Turn {
    let mut has_words = false;
    for message in chat.messages.iter().filter(|message| is_for_ais(message)) {
        let Some(number) = message.number.filter(|number| *number > after) else { continue };
        let is_busy = |ai: &&MemberView| {
            ai.read < number && ai.reach == Reach::Here && !ai.is_me && !given_up.contains(&ai.address)
        };
        let before = order(chat, message).into_iter().take_while(|ai| ai.address != me);
        let waits_for: Vec<_> = before.filter(is_busy).map(|ai| ai.address).collect();
        if !waits_for.is_empty() {
            return Turn { until: number - 1, waits_for, has_words };
        }
        has_words = true;
    }
    Turn { until: last_number(chat), waits_for: Vec::new(), has_words }
}

/// Whether somebody talks to this AI by its name. When several have the same one, only the first of them is meant.
pub fn is_called(chat: &ChatView, me: Address, message: &Message, words: &str) -> bool {
    let Some(name) = chat.member(me).map(|member| &member.name) else { return false };
    let is_namesake = |ai: &&MemberView| ai.name.to_lowercase() == name.to_lowercase();
    calls(words, name) && order(chat, message).iter().find(|ai| is_namesake(ai)).is_none_or(|ai| ai.address == me)
}

/// What AIs may have an answer to. They never answer each other, or that would go on forever.
fn is_for_ais(message: &Message) -> bool {
    !message.is_ai && matches!(message.body, Body::Text { .. })
}

/// The AIs of the chat in the order in which they can answer a message: the one that it answers or that is called by
/// its name, that of a home that is mentioned, that of whoever wrote it, and then the others.
fn order<'a>(chat: &'a ChatView, message: &Message) -> Vec<&'a MemberView> {
    let (text, answers) = match &message.body {
        Body::Text { text, answers, .. } => (text.as_str(), answers.as_ref()),
        _ => ("", None),
    };
    let answered = answers.and_then(|quote| chat.messages.iter().rfind(|it| it.id == quote.message)).map(|it| it.from);
    let mut all: Vec<_> = chat.ais().collect();
    all.sort_by_cached_key(|ai| {
        let home = ai.address.home;
        let mentions = || chat.homes.iter().any(|it| it.key == home && mentions(text, &it.name));
        (answered != Some(ai.address), !calls(text, &ai.name), !mentions(), home != message.from.home, ai.address)
    });
    all
}

/// Whether a text has the name of a home in it, also as in “the Hansens' assistant” or “Hansen” for The Hansens.
fn mentions(text: &str, home: &str) -> bool {
    /// Shorter ones are in too many texts.
    const SHORTEST: usize = 4;
    let words = |text: &str| -> Vec<String> {
        let words =
            text.split(|letter: char| !letter.is_alphanumeric()).filter(|word| word.chars().count() >= SHORTEST);
        words.map(str::to_lowercase).collect()
    };
    let text = words(text);
    let is_like =
        |word: &String, name: &String| word.starts_with(name.as_str()) || name.strip_suffix('s') == Some(word);
    let is_there = |name: &String| text.iter().any(|word| is_like(word, name));
    // Such as Home of the Hansens: with every word of it, or it could be any home.
    let home = words(home);
    !home.is_empty() && home.iter().all(is_there)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_home_is_mentioned() {
        for text in ["What does the Hansens' assistant say?", "ask hansen", "The Hansens know that"] {
            assert!(mentions(text, "The Hansens"), "{text}");
        }
        for text in ["Assistant, what is up?", "Hans is here", "hand me that", ""] {
            assert!(!mentions(text, "The Hansens"), "{text}");
        }
        assert!(!mentions("The cat", "The"));
    }
}
