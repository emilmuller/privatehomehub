//! What the AI says in a chat between people: words, things to use, and the steps on the way. The same shape while it is
//! still at work, so that everybody sees it grow.
//!
//! The AI of a chat cannot reach anything that belongs to a single person, so there is nothing in its steps that its
//! members may not see.

use std::{collections::HashMap, ops::RangeInclusive, sync::Arc};

use hub_ai::Part;
use hub_protocol::{
    activity::ModelRequest,
    ai::{AiEvent, AnswerPart, ChatAnswer, ChatStep, Made, StepState},
    screens::{Look, Touch},
};
use jiff::Timestamp;
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

use crate::{
    account::Account,
    books::{Body, Entry},
    chat::QUIET,
    context::Seen,
    hidden, journal, tools,
};

/// In characters.
const LONGEST_TITLE: usize = 80;

/// Puts together an answer from what is in the books.
pub struct Composer {
    account: Arc<Account>,
    talk: Uuid,
    /// The last entry before this answer.
    after: Option<Uuid>,
    /// What pieces showed when they were made, by call.
    looks: HashMap<String, Look>,
    so_far: ChatAnswer,
}

impl Composer {
    /// Has to be made before the AI begins.
    pub async fn new(account: Arc<Account>, talk: Uuid) -> anyhow::Result<Self> {
        let after = entries(&account, talk).await?.last().map(|entry| entry.id);
        Ok(Self { account, talk, after, looks: HashMap::new(), so_far: ChatAnswer::default() })
    }

    /// For what the AI said by itself: everything since the hub last told it something.
    pub fn of_the_last_turn(account: Arc<Account>, talk: Uuid, path: &[Entry]) -> Self {
        let is_told = |entry: &&Entry| matches!(entry.body, Body::Person { .. } | Body::Notice { .. });
        let after = path.iter().rfind(is_told).map(|entry| entry.id);
        Self { account, talk, after, looks: HashMap::new(), so_far: ChatAnswer::default() }
    }

    /// Tells how far the answer is whenever it grows, and never ends by itself. Nothing is told until it is clear that
    /// there is something to say.
    pub async fn follow(&mut self, mut tell: impl FnMut(ChatAnswer) + Send) {
        let mut events = self.account.listen();
        let mut last = None;
        loop {
            let is_new = match events.recv().await {
                Ok(event) => match event {
                    AiEvent::Entry { conversation, .. } if conversation == self.talk => true,
                    AiEvent::Text { conversation, .. }
                    | AiEvent::Thinking { conversation, .. }
                    | AiEvent::DraftDropped { conversation }
                        if conversation == self.talk =>
                    {
                        false
                    }
                    _ => continue,
                },
                Err(RecvError::Lagged(_)) => true,
                Err(RecvError::Closed) => return std::future::pending().await,
            };
            if is_new && let Err(error) = self.read().await {
                tracing::warn!("An answer cannot be shown while it is written: {error:#}");
            }
            let draft = self.account.draft(self.talk).unwrap_or_default();
            let mut answer = self.so_far.clone();
            answer.parts.extend(thoughts(&draft.thinking));
            answer.parts.extend(worth_showing(&draft.text).map(|text| AnswerPart::Text { text: text.into() }));
            if !answer.parts.is_empty() && last.as_ref() != Some(&answer) {
                tell(answer.clone());
                last = Some(answer);
            }
        }
    }

    /// The whole answer, once the AI is done. Nothing if it decided to say nothing. `asks` is a question that it waits
    /// for, which is not in the books of the conversation.
    pub async fn finish(mut self, asks: Option<String>) -> anyhow::Result<Option<ChatAnswer>> {
        self.read().await?;
        let mut answer = self.so_far;
        // What still waits has not happened.
        answer.parts.retain(|part| !matches!(part, AnswerPart::Step { state: StepState::Working, .. }));
        answer.parts.extend(asks.map(|text| AnswerPart::Text { text }));
        let says = |part: &AnswerPart| matches!(part, AnswerPart::Text { .. } | AnswerPart::Piece { .. });
        let is_quiet = entries(&self.account, self.talk).await?.iter().rev().find_map(|entry| match &entry.body {
            Body::Ai { reply, .. } => Some(reply.text().trim().starts_with(QUIET)),
            _ => None,
        });
        Ok((answer.parts.iter().any(says) && is_quiet != Some(true)).then_some(answer))
    }

    async fn read(&mut self) -> anyhow::Result<()> {
        let path = entries(&self.account, self.talk).await?;
        // Summaries do not take anything out of the path.
        let start = path.iter().position(|entry| Some(entry.id) == self.after).map(|at| at + 1);
        // Begins with the first entry if there was none before, and with nothing if everything is gone.
        let start = start.unwrap_or(if self.after.is_none() { 0 } else { path.len() });
        let (before, new) = path.split_at(start);
        let mut answer = ChatAnswer::default();
        for entry in new {
            match &entry.body {
                Body::Ai { reply, made } => {
                    for part in &reply.parts {
                        if let Part::Call(call) = part
                            && let Some(words) = tools::shown_words(&call.name, &call.input)
                        {
                            answer.parts.push(AnswerPart::Text { text: words.into() });
                        }
                        if let Part::Thinking { text } = part {
                            answer.parts.extend(thoughts(text));
                        }
                        answer.parts.extend(self.part(part));
                    }
                    if let Some(made) = made {
                        add(&mut answer.made, made);
                        answer.entry = Some(entry.id);
                    }
                }
                Body::Result { call, name, failed, extras, .. } => {
                    // What models did inside of a step is a part of what the answer took, but it is not theirs.
                    let by = answer.made.as_ref().map(|made| made.by.clone());
                    extras.record.requests().for_each(|made| add(&mut answer.made, made));
                    if let Some((made, by)) = answer.made.as_mut().zip(by) {
                        made.by = by;
                    }
                    let is_there =
                        |part: &AnswerPart| matches!(part, AnswerPart::Step { call: other, .. } if other == call);
                    if !answer.parts.iter().any(is_there) {
                        // Somebody had to allow it first.
                        answer.parts.extend(find(before, call).and_then(|call| self.part(&Part::Call(call.clone()))));
                    }
                    let piece = if name == tools::SHOW && !failed {
                        self.piece(&path, call, &extras.elements).await
                    } else {
                        None
                    };
                    if let Some(at) = answer.parts.iter().position(is_there) {
                        match piece {
                            Some(piece) => answer.parts[at] = piece,
                            // The AI tries again, and people only care for what comes out.
                            None if name == tools::SHOW => {
                                answer.parts.remove(at);
                            }
                            None => {
                                if let AnswerPart::Step { state, .. } = &mut answer.parts[at] {
                                    *state = if *failed { StepState::Failed } else { StepState::Done };
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        self.so_far = answer;
        Ok(())
    }

    fn part(&self, part: &Part) -> Option<AnswerPart> {
        match part {
            Part::Text { text } => worth_showing(text).map(|text| AnswerPart::Text { text: text.into() }),
            Part::Call(call) => Some(AnswerPart::Step {
                call: call.id.clone(),
                name: call.name.clone(),
                title: hidden::text(&tools::title(&call.name, &call.input)),
                state: StepState::Working,
            }),
            Part::Thinking { .. } | Part::Web(_) => None,
        }
    }

    /// What a piece shows at this moment.
    async fn piece(&mut self, path: &[Entry], id: &str, allowed: &[Uuid]) -> Option<AnswerPart> {
        let input = &find(path, id)?.input;
        if !self.looks.contains_key(id) {
            let look =
                tools::touch(&self.account, (self.talk, id, input), allowed, Touch::default(), None).await.ok()??;
            self.looks.insert(id.into(), look);
        }
        let title = tools::shown_title(tools::SHOW, input).unwrap_or_default().into();
        let is_live = input["code"].as_str().is_some_and(hub_screens::is_live);
        Some(AnswerPart::Piece { call: id.into(), title, look: self.looks.get(id)?.clone(), is_live })
    }
}

async fn entries(account: &Account, talk: Uuid) -> anyhow::Result<Vec<Entry>> {
    Ok(account.books.look_at(talk).await?.map(|look| look.path).unwrap_or_default())
}

fn find<'a>(path: &'a [Entry], id: &str) -> Option<&'a hub_ai::ToolCall> {
    path.iter().rev().find_map(|entry| match &entry.body {
        Body::Ai { reply, .. } => reply.calls().find(|call| call.id == id),
        _ => None,
    })
}

/// The titles of what the AI thought about. Some models give whole texts instead, which are not for everybody to read.
fn thoughts(text: &str) -> impl Iterator<Item = AnswerPart> {
    let titles = text.lines().map(|line| line.trim().trim_matches('*')).filter(|line| !line.is_empty());
    titles
        .filter(|line| line.chars().count() <= LONGEST_TITLE)
        .map(|line| AnswerPart::Thought { title: hidden::text(line) })
}

/// Leaves out how the AI says that it says nothing, also while it is only beginning to say it.
fn worth_showing(text: &str) -> Option<&str> {
    let text = text.trim();
    let text = match text.rfind('[') {
        Some(at) if QUIET.starts_with(&text[at..]) => text[..at].trim_end(),
        _ => text,
    };
    (!text.is_empty() && !text.starts_with(QUIET)).then_some(text)
}

fn add(sum: &mut Option<Made>, made: &Made) {
    let Some(sum) = sum else {
        *sum = Some(made.clone());
        return;
    };
    sum.by = made.by.clone();
    sum.dollars += made.dollars;
    sum.costs.extend(made.costs.iter().cloned());
    sum.read += made.read;
    sum.remembered += made.remembered;
    sum.written += made.written;
    sum.milliseconds += made.milliseconds;
    sum.requests = sum.requests.zip(made.requests).map(|(sum, more)| sum + more);
}

/// What went into a step and what came out.
pub async fn step(account: &Account, talk: Uuid, id: &str) -> anyhow::Result<Option<ChatStep>> {
    let path = entries(account, talk).await?;
    let Some(call) = find(&path, id) else { return Ok(None) };
    let result = path.iter().find_map(|entry| match &entry.body {
        Body::Result { call, output, failed, extras, .. } if call == id => {
            Some((hidden::text(output), *failed, extras))
        }
        _ => None,
    });
    let record = match &result {
        Some((.., extras)) => hidden::record(&extras.record),
        None => {
            let calls = account.books.calls(talk).await?;
            let running = calls.iter().find(|call| call.call.id == id);
            running.map(|call| account.running.record(call.id)).unwrap_or_default()
        }
    };
    Ok(Some(ChatStep {
        name: call.name.clone(),
        title: hidden::text(&tools::title(&call.name, &call.input)),
        input: hidden::value(&call.input),
        failed: result.as_ref().is_some_and(|(_, failed, _)| *failed),
        sent: result.as_ref().map(|(.., extras)| extras.sent.clone()).unwrap_or_default(),
        deed: result.as_ref().and_then(|(.., extras)| extras.deed),
        saved: result.as_ref().map(|(.., extras)| hidden::saved(&extras.saved)).unwrap_or_default(),
        output: result.map(|(output, ..)| output),
        record,
    }))
}

/// Exactly what a model got to read before it wrote this, and what it wrote.
pub async fn request(account: &Account, talk: Uuid, answer: Uuid) -> anyhow::Result<Option<ModelRequest>> {
    let path = entries(account, talk).await?;
    Ok(path.iter().position(|entry| entry.id == answer).and_then(|at| asked(&path, at)))
}

/// The newest are enough to see what a model gets.
const REQUESTS: usize = 20;

/// The same for the newest that a model wrote in this time, the newest first.
pub async fn requests(
    account: &Account,
    talk: Uuid,
    when: RangeInclusive<Timestamp>,
) -> anyhow::Result<Vec<ModelRequest>> {
    let path = entries(account, talk).await?;
    let then = (0..path.len()).rev().filter(|at| when.contains(&path[*at].created_at));
    Ok(then.filter_map(|at| asked(&path, at)).take(REQUESTS).collect())
}

fn asked(path: &[Entry], at: usize) -> Option<ModelRequest> {
    let Body::Ai { reply, made: Some(made) } = &path[at].body else { return None };
    let input = journal::input(&Seen::of(&path[..at]).request("look", "", false));
    Some(ModelRequest { at: path[at].created_at, made: made.clone(), input, output: journal::output(reply) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thoughts_are_titles_and_never_whole_texts() {
        let text = "\n\nComparing the sources\n\n\n**Drawing the chart**\n".to_owned() + &"A long text. ".repeat(10);
        let titles: Vec<_> = thoughts(&text).collect();
        let title = |title: &str| AnswerPart::Thought { title: title.into() };
        assert_eq!(titles, [title("Comparing the sources"), title("Drawing the chart")]);
    }

    #[test]
    fn quiet_never_shows_up() {
        for beginning in ["[", " [qui", "[quiet]", "[quiet] or so"] {
            assert_eq!(worth_showing(beginning), None, "{beginning}");
        }
        assert_eq!(worth_showing("It is said. [quiet]"), Some("It is said."));
        assert_eq!(worth_showing("It is said. [qu"), Some("It is said."));
        assert_eq!(worth_showing("See [this](a)"), Some("See [this](a)"));
    }
}
