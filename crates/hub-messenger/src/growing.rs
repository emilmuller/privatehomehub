//! Answers of the AI that everybody in the chat sees grow while it writes them.
//!
//! Such an answer travels as signals. Each one has all of it so far and replaces the one before, so it does not matter
//! when one is lost. It has the id that its letter gets in the end, and the letter takes its place.

use std::{collections::HashMap, time::Duration};

use hub_protocol::ai::ChatAnswer;
use hub_tasks::Instant;
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::identity::Address;

/// As fast as it still looks better. The apps let the words in between flow.
pub(crate) const EVERY: Duration = Duration::from_millis(120);
/// Says so again when nothing changes, for example while the AI looks something up.
pub(crate) const STILL_THERE: Duration = Duration::from_secs(3);
/// Without any news it is gone, because the hub was switched off for example.
const LASTS: SignedDuration = SignedDuration::from_secs(10);

/// What a signal says.
#[derive(Clone, Serialize, Deserialize)]
struct Told {
    letter: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    answers: Option<Uuid>,
    /// `None` if nothing came of it.
    reply: Option<ChatAnswer>,
    /// Whoever writes does not know yet whether there is anything to say. Only other AIs hear of it, and wait.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    is_open: bool,
}

/// An answer as it is now.
#[derive(Debug, Clone)]
pub(crate) struct Growing {
    pub from: Address,
    pub since: Timestamp,
    pub until: Timestamp,
    pub answers: Option<Uuid>,
    pub reply: ChatAnswer,
    /// Nothing to see yet.
    pub is_open: bool,
}

/// What others write, by chat and by the id of the letter it becomes.
#[derive(Default)]
pub(crate) struct Heard(HashMap<Uuid, HashMap<Uuid, Growing>>);

impl Heard {
    /// Returns whether it was one. `waits` is for an AI that lets others finish.
    pub fn hear(
        &mut self,
        chat: Uuid,
        from: Address,
        data: &[u8],
        waits: bool,
        is_here: impl FnOnce(Uuid) -> bool,
    ) -> bool {
        let Ok(Told { letter, answers, reply, is_open }) = serde_json::from_slice(data) else { return false };
        let all = self.0.entry(chat).or_default();
        let now = Timestamp::now();
        let since = all.get(&letter).map_or(now, |before| before.since);
        // The letter itself can be faster than the last signal.
        match reply.filter(|_| (waits || !is_open) && !is_here(letter)) {
            Some(reply) => all.insert(letter, Growing { from, since, until: now + LASTS, answers, reply, is_open }),
            None => all.remove(&letter),
        };
        true
    }

    /// Those of one chat, the oldest first.
    pub fn of(&self, chat: Uuid, now: Timestamp) -> Vec<(Uuid, &Growing)> {
        let all = self.0.get(&chat).into_iter().flatten().filter(|(_, one)| one.until > now);
        let mut all: Vec<_> = all.map(|(letter, one)| (*letter, one)).collect();
        all.sort_by_key(|(letter, one)| (one.since, *letter));
        all
    }

    pub fn forget(&mut self, chat: Uuid, letter: Uuid) {
        if let Some(all) = self.0.get_mut(&chat) {
            all.remove(&letter);
        }
    }

    /// When the first of them is gone if nothing more comes.
    pub fn next_end(&self, now: Timestamp) -> Option<Timestamp> {
        self.0.values().flat_map(HashMap::values).map(|one| one.until).filter(|until| *until > now).min()
    }
}

/// What this device writes at the moment.
#[derive(Default)]
pub(crate) struct Writing(HashMap<Uuid, Mine>);

struct Mine {
    chat: Uuid,
    data: Vec<u8>,
    is_news: bool,
    is_over: bool,
    told: Option<Instant>,
}

impl Writing {
    /// Says that something may come, before there is anything to see.
    pub fn think(&mut self, chat: Uuid, letter: Uuid) {
        let told = Told { letter, answers: None, reply: Some(ChatAnswer::default()), is_open: true };
        let data = serde_json::to_vec(&told).expect("plain data");
        self.0.insert(letter, Mine { chat, data, is_news: true, is_over: false, told: None });
    }

    pub fn tell(&mut self, chat: Uuid, letter: Uuid, answers: Option<Uuid>, reply: Option<&ChatAnswer>) {
        let told = Told { letter, answers, reply: reply.cloned(), is_open: false };
        let data = serde_json::to_vec(&told).expect("plain data");
        let told = self.0.get(&letter).and_then(|mine| mine.told);
        // Nobody has to hear that something is over that they never heard of.
        if reply.is_none() && told.is_none() {
            self.0.remove(&letter);
            return;
        }
        self.0.insert(letter, Mine { chat, data, is_news: true, is_over: reply.is_none(), told });
    }

    /// The letter says it now.
    pub fn is_said(&mut self, letter: Uuid) {
        self.0.remove(&letter);
    }

    pub fn is_nothing(&self) -> bool {
        self.0.is_empty()
    }

    /// The next thing to say: the chat, the letter and the signal.
    pub fn next(&mut self) -> Option<(Uuid, Uuid, Vec<u8>)> {
        let is_due = |mine: &Mine| mine.is_news || mine.told.is_none_or(|told| told.elapsed() >= STILL_THERE);
        let (&letter, mine) = self.0.iter_mut().filter(|(_, mine)| is_due(mine)).min_by_key(|(_, mine)| mine.told)?;
        (mine.is_news, mine.told) = (false, Some(Instant::now()));
        let next = (mine.chat, letter, mine.data.clone());
        if mine.is_over {
            self.0.remove(&letter);
        }
        Some(next)
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::ai::AnswerPart;

    use super::*;

    fn reply(text: &str) -> ChatAnswer {
        ChatAnswer { parts: vec![AnswerPart::Text { text: text.into() }], ..ChatAnswer::default() }
    }

    #[test]
    fn everybody_gets_the_newest_until_the_letter_comes() {
        let (chat, letter) = (Uuid::new_v4(), Uuid::now_v7());
        let from = Address { home: hub_protocol::HubKey([7; 32]), account: Uuid::new_v4() };
        let (mut writing, mut heard) = (Writing::default(), Heard::default());
        writing.tell(chat, letter, None, Some(&reply("It")));
        writing.tell(chat, letter, None, Some(&reply("It is")));
        let (_, about, data) = writing.next().unwrap();
        assert_eq!(about, letter);
        assert!(writing.next().is_none(), "nothing is said twice in a row");

        assert!(heard.hear(chat, from, &data, false, |_| false));
        let now = Timestamp::now();
        assert_eq!(heard.of(chat, now)[0].1.reply, reply("It is"));
        assert!(heard.of(chat, now + LASTS + LASTS).is_empty(), "without news it is gone");

        // Slower than the letter.
        heard.forget(chat, letter);
        assert!(heard.hear(chat, from, &data, false, |id| id == letter));
        assert!(heard.of(chat, now).is_empty());
    }

    #[test]
    fn what_comes_to_nothing_goes_away() {
        let (chat, seen, unseen) = (Uuid::new_v4(), Uuid::now_v7(), Uuid::now_v7());
        let mut writing = Writing::default();
        writing.tell(chat, unseen, None, Some(&reply("Hm")));
        writing.tell(chat, unseen, None, None);
        assert!(writing.is_nothing(), "nobody has heard of it");

        writing.tell(chat, seen, None, Some(&reply("Hm")));
        writing.next().unwrap();
        writing.tell(chat, seen, None, None);
        let (_, _, data) = writing.next().unwrap();
        assert!(serde_json::from_slice::<Told>(&data).unwrap().reply.is_none());
        assert!(writing.is_nothing());
    }

    #[test]
    fn only_those_who_wait_hear_that_something_may_come() {
        let (chat, letter) = (Uuid::new_v4(), Uuid::now_v7());
        let from = Address { home: hub_protocol::HubKey([7; 32]), account: Uuid::new_v4() };
        let mut writing = Writing::default();
        writing.think(chat, letter);
        let (_, _, data) = writing.next().unwrap();
        let (mut person, mut ai) = (Heard::default(), Heard::default());
        assert!(person.hear(chat, from, &data, false, |_| false));
        assert!(ai.hear(chat, from, &data, true, |_| false));
        let now = Timestamp::now();
        assert!(person.of(chat, now).is_empty() && ai.of(chat, now)[0].1.is_open);

        // It says something after all.
        writing.tell(chat, letter, None, Some(&reply("Yes")));
        let (_, _, data) = writing.next().unwrap();
        for heard in [&mut person, &mut ai] {
            assert!(heard.hear(chat, from, &data, false, |_| false));
            assert!(!heard.of(chat, now)[0].1.is_open);
        }
    }
}
