//! Writes down what the AI does, so that people can read on the page Activity what happened, why, what it looked at, which
//! model it used and what left the home.
//!
//! All that happens in one conversation, or each time that a task does its work on a day, is one line there. Requests to a
//! model outside of a conversation are lines of their own, each with exactly what the model got to read. In a conversation
//! people see that with each answer.

use futures::future::BoxFuture;
use hub_ai::{Content, Message, Model, Reply, Request, Usage, cost};
use hub_home::Entry;
use hub_protocol::{
    activity::{InputPart, ModelRequest},
    ai::{Conversation, ConversationKind, Cost, CostOf, Made},
};
use jiff::Timestamp;
use serde_json::Value;
use uuid::Uuid;

use crate::{
    Shared,
    account::{Account, WorksFor},
    context, hidden,
    standins::Candidate,
    tidy, tools,
};

/// Nobody reads more than that, and it is kept for a month.
const LONGEST: usize = 200_000;

/// What a request to a model is for, and who may read about it.
#[derive(Debug, Clone)]
pub struct Occasion {
    /// Accounts and groups. `None` is everyone at home.
    owners: Vec<Option<Uuid>>,
    entry: Entry,
}

impl Occasion {
    /// `key` is the same whenever this happens, such as `mail`. `title` says what happened, such as `Sorted new mail`.
    pub fn new(owner: Option<Uuid>, key: impl Into<String>, title: impl Into<String>) -> Self {
        Self { owners: vec![owner], entry: Entry::assistant(key, title) }
    }

    /// Something else that is needed for this. The same people can read about it.
    pub(crate) fn beside(&self, key: impl Into<String>, title: impl Into<String>) -> Self {
        Self { owners: self.owners.clone(), entry: Entry::assistant(key, title) }
    }

    pub fn because(self, reason: impl Into<String>) -> Self {
        Self { entry: self.entry.because(reason), ..self }
    }
}

/// What the model gets to read, in parts that have a name for people.
pub fn input(request: &Request<'_>) -> Vec<InputPart> {
    let mut parts = Vec::new();
    let mut add = |title: String, text: String| {
        let text = tools::cut(&hidden::text(&text).replace('\0', ""), LONGEST);
        parts.push(InputPart { title, text });
    };
    if !request.system.is_empty() {
        add("Instructions".into(), request.system.into());
    }
    let known: Vec<String> =
        request.known_tools().map(|tool| format!("{}\n{}\n{}", tool.name, tool.description, tool.input)).collect();
    if !known.is_empty() {
        add(format!("Tools ({})", known.len()), known.join("\n\n"));
    }
    let messages: Vec<String> = request.messages.iter().map(message).collect();
    let (shared, rest) = messages.split_at(request.shared.min(messages.len()));
    if !shared.is_empty() {
        add("Background".into(), shared.join("\n\n"));
    }
    if !rest.is_empty() {
        let title = if rest.len() == 1 { "Request" } else { "Conversation" };
        add(title.into(), rest.join("\n\n"));
    }
    parts
}

/// A picture is there as a remark, because nobody could read its data.
fn message(message: &Message) -> String {
    match message {
        Message::User { content } => {
            let content = content.iter().map(|one| match one {
                Content::Text { text } => text.clone(),
                Content::Image { data, .. } => format!("[Picture, {} KB]", data.len() * 3 / 4 / 1024),
            });
            content.collect::<Vec<_>>().join("\n")
        }
        Message::Assistant(reply) => format!("[Assistant]\n{}", output(reply)),
        Message::Tool { name, output, pictures, .. } => {
            let pictures = pictures.iter().map(|one| format!("\n[Picture, {} KB]", one.data.len() * 3 / 4 / 1024));
            format!("[Output of {name}]\n{output}{}", pictures.collect::<String>())
        }
    }
}

pub fn output(reply: &Reply) -> String {
    let calls = reply.calls().map(|call| format!("[{}] {}", call.name, call.input));
    let text = reply.text();
    let parts = std::iter::once(text.trim().to_owned()).filter(|text| !text.is_empty()).chain(calls);
    hidden::text(&parts.collect::<Vec<_>>().join("\n"))
}

pub fn made(
    Candidate { model, choice, .. }: &Candidate,
    request: &Request<'_>,
    usage: Usage,
    milliseconds: u64,
) -> Made {
    Made {
        by: choice.clone(),
        dollars: cost(model, usage),
        read: usage.input,
        remembered: usage.cached,
        written: usage.output,
        milliseconds,
        requests: Some(1),
        costs: costs(model, request, usage),
        instead: None,
        work: None,
    }
}

/// Providers only say how much a model read in all, so it is divided up by how long each part is. What they remember is
/// always the beginning, and costs a fraction of the rest.
fn costs(model: &Model, request: &Request<'_>, usage: Usage) -> Vec<Cost> {
    let all = cost(model, usage);
    if all <= 0. {
        return Vec::new();
    }
    let (background, conversation) = request.messages.split_at(request.shared.min(request.messages.len()));
    let long = |messages: &[Message]| messages.iter().map(context::message_tokens).sum::<usize>();
    let tools = request.known_tools().map(|tool| tool.size() / 3).sum();
    let parts = [
        (CostOf::Tools, tools),
        (CostOf::Instructions, context::tokens(request.system)),
        (CostOf::Background, long(background)),
        (CostOf::Conversation, long(conversation)),
    ];
    let sum = parts.iter().map(|(_, tokens)| tokens).sum::<usize>() as f64;
    if sum <= 0. {
        // Notes about a conversation are written in several rounds, and all that they read is that.
        return vec![Cost { of: CostOf::Conversation, tokens: usage.input, dollars: all }];
    }
    let mut remembered = usage.cached;
    let read = parts.map(|(of, tokens)| {
        // The shortest message is still a part of it, next to long instructions.
        let input = ((tokens as f64 / sum * usage.input as f64).round() as u64).max(u64::from(tokens > 0));
        let cached = input.min(remembered);
        remembered -= cached;
        (of, input, Usage { input, cached, ..Usage::default() })
    });
    let output = Usage { output: usage.output, ..Usage::default() };
    let searches = Usage { searches: usage.searches, ..Usage::default() };
    let rest = [(CostOf::Output, usage.output, output), (CostOf::WebSearch, u64::from(usage.searches), searches)];
    let mut costs: Vec<_> = read
        .into_iter()
        .chain(rest)
        .map(|(of, tokens, usage)| Cost { of, tokens, dollars: cost(model, usage) })
        .filter(|cost| cost.dollars > 0.)
        .collect();
    // A model can have a higher price for long requests.
    let known: f64 = costs.iter().map(|cost| cost.dollars).sum();
    costs.iter_mut().for_each(|cost| cost.dollars *= all / known);
    costs
}

impl Shared {
    /// In a box, because it happens deep inside of everything that the AI does, and an entry is large.
    fn note(&self, owners: Vec<Option<Uuid>>, entry: Entry) -> BoxFuture<'_, ()> {
        let entry = Box::new(entry);
        Box::pin(async move {
            for owner in owners {
                self.journal.write(owner, (*entry).clone()).await;
            }
        })
    }

    /// Writes down what a model was asked for this, and what it answered. People find it again under this id.
    pub(crate) async fn note_request(
        &self,
        occasion: &Occasion,
        request: &Request<'_>,
        reply: &Reply,
        made: Made,
    ) -> Uuid {
        let id = Uuid::now_v7();
        let request = ModelRequest { at: Timestamp::now(), made, input: input(request), output: output(reply) };
        self.note(occasion.owners.clone(), occasion.entry.clone().asked(id, request)).await;
        id
    }

    pub(crate) async fn note_problem(&self, occasion: &Occasion, problem: String) {
        self.note(occasion.owners.clone(), occasion.entry.clone().failed(problem)).await;
    }
}

/// Where all that happens in a conversation is written down.
pub fn key(talk: &Conversation) -> String {
    match (talk.kind, talk.task, talk.parent) {
        (ConversationKind::Task, Some(task), _) => format!("task:{task}"),
        (ConversationKind::Helper, _, Some(parent)) => format!("talk:{parent}"),
        _ => format!("talk:{}", talk.id),
    }
}

impl Account {
    /// Who can read what the AI does here. For a chat, that is whoever is in it.
    fn owners(&self) -> Vec<Option<Uuid>> {
        match &self.works_for {
            WorksFor::Person { user, .. } => vec![Some(*user)],
            WorksFor::Home => vec![None],
            WorksFor::Group(group) => vec![Some(group.id())],
            WorksFor::Chat(chat) => {
                let people = chat.room().people.into_iter().filter(|member| !member.is_guest);
                people.filter_map(|member| member.account).map(Some).collect()
            }
        }
    }

    pub fn note(&self, entry: Entry) -> BoxFuture<'_, ()> {
        self.hub.note(self.owners(), entry)
    }

    /// Something that happens outside of a conversation.
    pub fn occasion(&self, key: impl Into<String>, title: impl Into<String>) -> Occasion {
        Occasion { owners: self.owners(), entry: Entry::assistant(key, title) }
    }

    /// Something that belongs to a conversation, such as finding a title for it.
    pub fn part_of(&self, talk: &Conversation, title: impl Into<String>) -> Occasion {
        Occasion { entry: self.part(talk, title), owners: self.owners() }
    }

    /// The same, to be added to.
    pub fn part(&self, talk: &Conversation, title: impl Into<String>) -> Entry {
        Entry { is_part: true, conversation: self.opens(talk), ..Entry::assistant(key(talk), title) }
    }

    /// The conversation that people can open to see more.
    pub fn opens(&self, talk: &Conversation) -> Option<Uuid> {
        match talk.kind {
            _ if !matches!(self.works_for, WorksFor::Person { .. } | WorksFor::Home) => None,
            ConversationKind::Helper => None,
            _ => Some(talk.id),
        }
    }

    /// What the AI does in a conversation, as it is now.
    pub fn work_in(&self, talk: &Conversation) -> Entry {
        let title = match (&self.works_for, talk.kind) {
            (_, ConversationKind::Helper) => return self.part(talk, format!("Helped with “{}”", talk.title)),
            (WorksFor::Chat(chat), ConversationKind::Chat) => format!("Replied in {}", chat.called()),
            (_, ConversationKind::Chat) => title(talk),
            (_, ConversationKind::Task) => format!("Ran the task “{}”", talk.title),
            // What it learned from a conversation right after it.
            (_, ConversationKind::Tidying) if talk.title != tidy::TITLE => talk.title.clone(),
            (WorksFor::Home, ConversationKind::Tidying) => "Updated the knowledge base".into(),
            (_, ConversationKind::Tidying) => "Updated its memory and skills".into(),
            (_, ConversationKind::Idea) if talk.title.is_empty() => "Looked into something".into(),
            (_, ConversationKind::Idea) => format!("Worked on the suggestion “{}”", talk.title),
        };
        Entry { conversation: self.opens(talk), ..Entry::assistant(key(talk), title) }
    }

    /// It has another title now.
    pub async fn note_title(&self, talk: &Conversation) {
        if talk.kind != ConversationKind::Chat || self.chat().is_some() {
            return;
        }
        for owner in self.owners() {
            if let Err(error) = self.hub.journal.rename(owner, &key(talk), &title(talk)).await {
                tracing::warn!("The title of a chat could not be changed in Activity: {error}");
            }
        }
    }

    /// The lines about a conversation, by whose they are.
    pub async fn activity_of(&self, talk: &Conversation) -> anyhow::Result<Vec<(Option<Uuid>, Vec<Value>)>> {
        let mut all = Vec::new();
        for owner in self.owners() {
            all.push((owner, self.hub.journal.lines(owner, &key(talk)).await?));
        }
        Ok(all)
    }

    /// The other way around, once somebody has restored the conversation.
    pub async fn bring_activity_back(&self, lines: Vec<(Option<Uuid>, Vec<Value>)>) {
        for (owner, lines) in lines {
            if let Err(error) = self.hub.journal.bring_back(owner, &lines).await {
                tracing::warn!("What happened in a conversation could not be restored in Activity: {error}");
            }
        }
    }

    /// Whoever deletes a conversation does not want to read about it either.
    pub async fn forget_activity(&self, talk: &Conversation) {
        for owner in self.owners() {
            if let Err(error) = self.hub.journal.forget(owner, &key(talk)).await {
                tracing::warn!("What happened in a conversation could not be deleted from Activity: {error}");
            }
        }
    }
}

fn title(talk: &Conversation) -> String {
    match talk.title.as_str() {
        "" => "Answered in a chat".into(),
        title => format!("Answered in “{title}”"),
    }
}

#[cfg(test)]
mod tests {
    use hub_ai::ToolDefinition;

    use super::*;

    #[test]
    fn people_can_read_everything_that_a_model_reads() {
        let picture = Content::Image { media_type: "image/png".into(), data: "A".repeat(4096) };
        let question = Content::Text { text: "What is this? My api_key: abcdef123456".into() };
        let messages = [Message::user("The home is in Oslo."), Message::User { content: vec![picture, question] }];
        let tool = |name: &str, on_request| ToolDefinition {
            name: name.into(),
            description: "Finds things.".into(),
            input: serde_json::json!({}),
            on_request,
        };
        let tools = [tool("search", false), tool("later", true)];
        let request =
            Request { system: "Be kind.", tools: &tools, messages: &messages, shared: 1, ..Request::default() };
        let parts = input(&request);
        let titles: Vec<_> = parts.iter().map(|part| part.title.as_str()).collect();
        assert_eq!(titles, ["Instructions", "Tools (1)", "Background", "Request"]);
        assert_eq!(parts[2].text, "The home is in Oslo.");
        assert_eq!(parts[3].text, "[Picture, 3 KB]\nWhat is this? My api_key: (hidden)");
    }
}
