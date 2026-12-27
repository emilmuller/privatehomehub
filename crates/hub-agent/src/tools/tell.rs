//! What the AI writes to itself in another conversation while both go on: a helper to another one, to whoever it helps or the
//! other way round, and one chat of a person to another chat of theirs.
//!
//! It comes in through the inbox like everything else, so nothing gets lost if the hub is switched off, and nobody has to
//! listen for it. All of these conversations are in the books of one person, so there is no way from here to anybody else.

use std::time::Duration;

use hub_protocol::ai::{ConversationKind, ConversationState};
use schemars::JsonSchema;
use serde::Deserialize;
use tokio::time::Instant;
use uuid::Uuid;

use super::{Failure, Job, Output, Work, cut, is_helper};
use crate::{
    books::{Body, Books, Entry, Letter, NewLetter, Talk},
    context,
    secrecy::Secrecy,
    show::{self, Writer},
};

/// Two that keep answering each other would never stop by themselves, and each answer costs money.
const MOST_AN_HOUR: i64 = 30;
/// Whoever waits does nothing else, and an answer also arrives later.
const LONGEST_WAIT: Duration = Duration::from_secs(10 * 60);
const LOOK_AGAIN: Duration = Duration::from_secs(5);
/// So much of what the other one said last is there for whoever waited for something else.
const LONGEST_LAST: usize = 4_000;

#[derive(Deserialize, JsonSchema)]
pub struct TellInput {
    /// The title of a helper, or the title or id of another conversation with this person. If you are a helper, leave it
    /// out to write to the one that you help.
    to: Option<String>,
    /// What to say. The other one can't see this conversation.
    text: String,
    /// Waits for the answer. Only if you can't do anything without it.
    #[serde(default)]
    wait: bool,
}

pub struct Tell;

impl Job for Tell {
    type Input = TellInput;
    const NAME: &'static str = "tell";
    const ABOUT: &'static str = "Writes to a helper, or to you in another conversation with this person, while the work there \
        goes on. It is read before the next step there, and whoever is done already starts again. For something that changes \
        what is done there, and for questions that can only be answered there.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        let to = input.to.as_deref().map(str::trim).filter(|to| !to.is_empty());
        match to {
            Some(to) if to.parse::<Uuid>().is_ok() => "Message to another chat".into(),
            Some(to) => format!("Message to “{to}”"),
            None => "Message to the main chat".into(),
        }
    }

    /// The app of somebody else has no conversation here that an answer could go to.
    fn is_offered(talk: &Talk) -> bool {
        !talk.shown.id.is_nil()
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let text = input.text.trim();
        if text.is_empty() {
            return Err(Failure("Say something".into()));
        }
        let (account, me) = (&work.account, &work.talk);
        let books = &account.books;
        let to = other(work, input.to.as_deref().map(str::trim).unwrap_or_default()).await?;
        let (id, name) = (to.shown.id, called(&to));
        let (writer, secrecy) = match () {
            () if is_helper(me) && me.shown.parent == Some(id) => (Writer::Helper, work.secrecy()),
            () if is_helper(me) => (Writer::Colleague, work.secrecy()),
            () if is_helper(&to) => (Writer::Lead, work.secrecy()),
            // What was said in a conversation is only for the person, as when it is opened.
            () => (Writer::Elsewhere(me.shown.id), Secrecy::Own),
        };
        let from = called(me);
        if books.messages_from(id, &show::message_from(&from)).await? >= MOST_AN_HOUR {
            let why =
                format!("You have written to “{name}” {MOST_AN_HOUR} times within an hour. Go on with what you know");
            return Err(Failure(why));
        }
        books.mark(id, &secrecy).await?;
        books.knows_from(id, me.shown.id).await?;
        let text = show::message(&from, writer, text);
        let letter = NewLetter::notice(work.origin, text, secrecy == Secrecy::Own).written_by(me.shown.id);
        Books::post(&mut *books.pool.acquire().await?, id, &letter).await?;
        account.nudge(id);
        if input.wait {
            return answer(work, id, &name).await.map(Into::into);
        }
        Ok(match is_busy(&to) {
            true => format!(
                "“{name}” is at work and reads this before the next step. An answer arrives here automatically."
            ),
            false => format!("“{name}” starts again because of this. An answer arrives here automatically."),
        }
        .into())
    }
}

/// Whether the AI has written to another conversation because of the last words of a person, so what comes back from there is
/// for them.
pub fn has_told(path: &[Entry]) -> bool {
    path.iter()
        .rev()
        .take_while(|entry| !matches!(entry.body, Body::Person { .. }))
        .any(|entry| matches!(&entry.body, Body::Ai { reply, .. } if reply.calls().any(|call| call.name == Tell::NAME)))
}

/// How a conversation is called for others.
fn called(talk: &Talk) -> String {
    match talk.shown.title.trim() {
        "" => "Another chat".into(),
        title => title.into(),
    }
}

fn is_busy(talk: &Talk) -> bool {
    matches!(talk.shown.state, ConversationState::Working | ConversationState::Waiting)
}

/// Who is meant. Whoever works because of something that came from outside only reaches its own helpers, which have the same
/// mark: otherwise a mail could talk to a chat in which nobody expects one.
async fn other(work: &Work, to: &str) -> Result<Talk, Failure> {
    let (books, me) = (&work.account.books, &work.talk);
    let lead = me.shown.parent.filter(|_| is_helper(me));
    if to.is_empty() {
        let lead = lead.ok_or_else(|| Failure("Say who it is for".into()))?;
        return books.talk(lead).await?.ok_or_else(|| Failure("The one you help is gone".into()));
    }
    let team = books.helpers(lead.unwrap_or(me.shown.id)).await?;
    let mut team: Vec<_> = team.into_iter().filter(|one| one.shown.id != me.shown.id).collect();
    let id = to.parse::<Uuid>().ok();
    let is_meant = |talk: &Talk| match id {
        Some(id) => talk.shown.id == id,
        None => is_called(talk, to),
    };
    // The newest one with this title has done the latest work.
    if let Some(at) = team.iter().rposition(is_meant) {
        return Ok(team.swap_remove(at));
    }
    if let Some(lead) = lead
        && let Some(lead) = books.talk(lead).await?
        && is_meant(&lead)
    {
        return Ok(lead);
    }
    let mut chats = Vec::new();
    if lead.is_none() && !me.from_outside && work.account.chat().is_none() {
        chats = books.talks().await?;
        chats.retain(|one| {
            one.shown.kind == ConversationKind::Chat && !one.shown.archived && one.shown.id != me.shown.id
        });
        let meant: Vec<_> = chats.iter().filter(|one| is_meant(one)).collect();
        match meant[..] {
            [] => {}
            [one] => return Ok(one.clone()),
            _ => return Err(Failure(format!("There are several, so take the id:\n{}", lines(&meant)))),
        }
    }
    let team: Vec<_> = team.iter().map(|one| format!("“{}”", one.shown.title)).collect();
    let mut why = match team.is_empty() {
        true => format!("There is no “{to}”."),
        false => format!("There is no “{to}”. The helpers are {}.", team.join(", ")),
    };
    if !chats.is_empty() {
        let latest: Vec<_> = chats.iter().take(8).collect();
        why += &format!(" These are the latest conversations, and search finds older ones:\n{}", lines(&latest));
    }
    Err(Failure(why))
}

fn is_called(talk: &Talk, name: &str) -> bool {
    talk.shown.title.trim().to_lowercase() == name.trim_matches(['“', '”', '"']).to_lowercase()
}

fn lines(talks: &[&Talk]) -> String {
    let line = |talk: &&Talk| {
        let now = if is_busy(talk) { ", at work now" } else { "" };
        format!("- “{}”, id {}{now}", called(talk), talk.shown.id)
    };
    talks.iter().map(line).collect::<Vec<_>>().join("\n")
}

/// Waits until there is something to read here, no matter from whom: two that wait for each other would do so forever.
async fn answer(work: &Work, other: Uuid, name: &str) -> Result<String, Failure> {
    let (books, me) = (&work.account.books, work.talk.shown.id);
    let mut news = work.account.news_in(me);
    let until = Instant::now() + LONGEST_WAIT;
    while Instant::now() < until {
        // In the order in which it happens there, backwards: it begins to work, reads, answers and ends.
        let is_read = books.letters(other).await?.is_empty();
        let talk = books.talk(other).await?;
        if books.letters(me).await?.iter().any(Letter::is_for_now) {
            return Ok(format!("“{name}” has got it, and there is something new for you. It comes next."));
        }
        let Some(talk) = talk else { return Ok(format!("“{name}” is gone")) };
        if let Some(asks) = talk.shown.asks.as_ref().filter(|_| is_read) {
            return Ok(format!("“{name}” waits for a person first: {asks}\nAn answer arrives here automatically."));
        }
        if let Some(problem) = talk.shown.problem.as_ref().filter(|_| is_read && !is_busy(&talk)) {
            return Ok(format!("“{name}” can't go on: {problem}"));
        }
        if is_read && !is_busy(&talk) {
            let last = context::answer(&books.path(talk.head).await?);
            return Ok(match last.trim() {
                "" => format!("“{name}” has read it and has nothing to say about it."),
                last => format!("“{name}” is done. This is what it said last:\n\n{}", cut(last, LONGEST_LAST)),
            });
        }
        let _ = match &mut news {
            Some(news) => tokio::time::timeout(LOOK_AGAIN, news.changed()).await.is_ok_and(|news| news.is_ok()),
            None => {
                tokio::time::sleep(LOOK_AGAIN).await;
                false
            }
        };
    }
    let minutes = LONGEST_WAIT.as_secs() / 60;
    Ok(format!("“{name}” has not answered within {minutes} minutes. If it does, that arrives here automatically."))
}
