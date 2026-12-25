//! Lets the model for small tasks answer what needs nothing but a few words, such as a hello or a thank you.
//!
//! It costs hundreds of times less than having the best model read its instructions, its tools and the conversation for
//! that. The small model gets none of them. It either answers, or says that somebody better has to, and then the
//! conversation goes on as if nobody had tried. So it cannot do anything wrong but choose badly between the two, and it is
//! told to give away whatever is not plainly simple.

use hub_ai::{Message, Part, Piece, Reply, Request, Stop};
use hub_protocol::{
    activity::InputPart,
    ai::{Content, ConversationKind, Made},
};

use crate::{
    account::{Account, WorksFor},
    books::{Body, Entry, Talk, said, text_of},
    context, journal,
    standins::Candidate,
    tools, writing,
};

/// Longer messages want something.
const LONGEST_MESSAGE: usize = 160;
/// How much of what was said before it gets to read.
const MOST_BEFORE: usize = 6;
const LONGEST_BEFORE: usize = 600;

/// What it says when somebody else has to answer.
const MORE: &str = "[more]";

const INSTRUCTIONS: &str = "\
You are the AI of a private home hub, and {person} writes to you. Here you only answer what needs nothing but a few words. \
Everything else goes to a better model, which knows their home and can look things up and do things.

Answer yourself only if the last message is a greeting, a goodbye, thanks, small talk, or a question with one well-known answer that \
never changes, such as a conversion, a spelling or what a word means. Write one or two sentences.

Write only [more] if the message
- asks about them, their home, their family, their things, plans, messages or data, or about you and what you can do,
- wants something done, changed, looked up, remembered, planned or made,
- answers something that you asked or offered, or tells you something about them,
- says that they or someone else is not well, or is about health, safety, law or money,
- depends on what is going on in the world, or refers to something that you do not see here,
- or if you are not sure.

# What you write
{writing}

{character}";

/// The request to the small model for the last message. None if it is not worth trying.
pub struct Try {
    system: String,
    messages: Vec<Message>,
}

impl Try {
    pub fn of(path: &[Entry], person: &str) -> Option<Self> {
        let Body::Person { content, note } = &path.last()?.body else { return None };
        let [Content::Text { text }] = &content[..] else { return None };
        if text.trim().is_empty() || text.chars().count() > LONGEST_MESSAGE {
            return None;
        }
        let before = path[..path.len() - 1].iter().filter_map(|entry| match &entry.body {
            Body::Person { content, .. } => Some(Message::user(tools::cut(&text_of(content), LONGEST_BEFORE))),
            Body::Ai { reply, .. } => {
                let text = said(reply);
                let parts = vec![Part::Text { text: tools::cut(&text, LONGEST_BEFORE) }];
                let reply = Reply { parts, stop: Stop::Done, usage: Default::default(), original: None };
                (!text.trim().is_empty()).then_some(Message::Assistant(reply))
            }
            _ => None,
        });
        let before: Vec<_> = before.collect();
        let mut messages = before[before.len().saturating_sub(MOST_BEFORE)..].to_vec();
        // A conversation begins with a person.
        while matches!(messages.first(), Some(Message::Assistant(_))) {
            messages.remove(0);
        }
        messages.push(Message::user(format!("{note}\n{text}")));
        let system = INSTRUCTIONS
            .replace("{person}", person)
            .replace("{writing}", writing::RULES)
            .replace("{character}", &context::character(path));
        Some(Self { system, messages })
    }

    pub fn request(&self) -> Request<'_> {
        Request {
            system: &self.system,
            messages: &self.messages,
            job: "simple answer",
            max_output: Some(1000),
            max_thinking: Some(0),
            ..Request::default()
        }
    }
}

/// Who answers simple messages here: the model for small tasks, unless somebody has chosen one for this conversation.
pub async fn who(account: &Account, talk: &Talk) -> sqlx::Result<Option<Candidate>> {
    let is_for_one = matches!(account.works_for, WorksFor::Person { .. });
    let is_talk = talk.shown.kind == ConversationKind::Chat && talk.shown.computer.is_none();
    let settings = &account.hub.settings;
    let small = settings.small_line(None).into_iter().next();
    let best = settings.line(None).into_iter().next();
    let (true, Some(small), Some(best)) = (is_for_one && is_talk, small, best) else { return Ok(None) };
    if !settings.is_for_routine(Some(&small.1.name)) || account.hub.absence(&small).is_some() {
        return Ok(None);
    }
    // Whoever chose the usual one wants what everyone gets.
    let is_chosen = account.chosen(&talk.shown).await?.is_some_and(|name| name != best.1.name);
    Ok((!is_chosen).then_some(small))
}

/// The answer to the last message, if it is simple. People see it while it is written.
pub async fn answer(account: &Account, talk: &Talk, path: &[Entry]) -> anyhow::Result<Option<(Reply, Made)>> {
    let Some(who) = who(account, talk).await? else { return Ok(None) };
    let Some(attempt) = Try::of(path, &name(account).await?) else { return Ok(None) };
    let id = talk.shown.id;
    let began = std::time::Instant::now();
    let request = attempt.request();
    // Nobody gets to see how it says that somebody else has to answer.
    let mut held = Some(String::new());
    let on_piece = |piece| {
        let Piece::Text(text) = piece else { return };
        match &mut held {
            Some(so_far) => {
                so_far.push_str(&text);
                if !MORE.starts_with(so_far.trim_start().get(..MORE.len()).unwrap_or(so_far.trim_start())) {
                    account.write(id, held.take().unwrap_or_default());
                }
            }
            None => account.write(id, text),
        }
    };
    let reply = match account.hub.reply(&who, &request, on_piece).await {
        Ok(reply) => reply,
        Err(error) => {
            tracing::info!("The small model could not answer a simple message: {error}");
            account.drop_draft(id);
            return Ok(None);
        }
    };
    let mut made = journal::made(&who, &request, reply.usage, began.elapsed().as_millis() as u64);
    let text = reply.text();
    if reply.stop != Stop::Done || text.trim().is_empty() || text.contains(MORE) {
        account.drop_draft(id);
        let occasion = account.part_of(&talk.shown, "Checked whether the message is simple");
        account.hub.note_request(&occasion, &request, &reply, made).await;
        return Ok(None);
    }
    made.is_simple = true;
    Ok(Some((reply, made)))
}

/// When a message was answered this way, what the model got to read for it.
pub async fn looked_at(account: &Account, path: &[Entry]) -> anyhow::Result<Vec<InputPart>> {
    let attempt = Try::of(path, &name(account).await?);
    Ok(attempt.map(|attempt| journal::input(&attempt.request())).unwrap_or_default())
}

async fn name(account: &Account) -> anyhow::Result<String> {
    let person = match &account.works_for {
        WorksFor::Person { person, .. } => account.home.home.person(*person).await?,
        _ => None,
    };
    Ok(person.map(|person| person.name).unwrap_or_else(|| "someone".into()))
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;
    use uuid::Uuid;

    use super::*;

    fn entry(body: Body) -> Entry {
        Entry { id: Uuid::now_v7(), created_at: Timestamp::now(), body }
    }

    fn says(text: &str) -> Entry {
        let content = vec![Content::Text { text: text.into() }];
        entry(Body::Person { content, note: "[Friday]".into() })
    }

    #[test]
    fn only_short_words_are_worth_trying() {
        assert!(Try::of(&[says("hello")], "Bob").is_some());
        assert!(Try::of(&[says(&"Please sort my mail. ".repeat(20))], "Bob").is_none());
        let picture = Content::Image { media_type: "image/png".into(), data: "aa".into() };
        assert!(Try::of(&[entry(Body::Person { content: vec![picture], note: String::new() })], "Bob").is_none());
        assert!(Try::of(&[], "Bob").is_none());
    }
}
