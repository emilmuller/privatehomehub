use std::collections::HashSet;

use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{
    Failure, Job, Output, Work,
    memory::{self, Remember},
    title,
};
use crate::{
    books::{Body, text_of},
    clock, search,
};

#[derive(Deserialize, JsonSchema)]
pub struct SearchInput {
    /// What it was about, in a few words.
    query: String,
}

pub struct SearchConversations;

impl Job for SearchConversations {
    type Input = SearchInput;
    const NAME: &'static str = "search_conversations";
    const ABOUT: &'static str = "Searches everything the person and you ever said to each other, in all \
        conversations and also in what was summarised away in this one.";

    fn title(input: &Self::Input) -> String {
        format!("Looking for “{}” in earlier conversations", input.query)
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let here = work.talk.shown.id;
        // What the AI still has in front of it does not have to be found.
        let was_shortened: bool =
            sqlx::query_scalar("select exists (select from entries where conversation_id = $1 and kind = 'summary')")
                .bind(here)
                .fetch_one(&work.account.books.pool)
                .await?;
        let except = (!was_shortened).then_some(here);
        let found = search::conversations(&work.account, &input.query, except, 12).await?;
        if found.is_empty() {
            return Ok("Nothing found.".into());
        }
        let zone = clock::zone(&work.account.books.time_zone().await?);
        let results = found.iter().map(|found| {
            let at = clock::written(found.created_at, &zone);
            format!(
                "conversation {} “{}”, {at}, entry {}:\n{}",
                found.conversation, found.title, found.entry, found.text
            )
        });
        let elsewhere = found.iter().any(|found| found.conversation != here);
        let mut text = results.collect::<Vec<_>>().join("\n\n");
        if elsewhere {
            text.push_str(
                "\n\n[If you said there that you would remember something and you do not know it any more, it was \
                 removed since. That may have been the person, so do not remember it again by yourself.]",
            );
        }
        Ok(Output { text, private: elsewhere })
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct ReadInput {
    conversation: Uuid,
    /// Page 1 is the newest.
    #[serde(default)]
    page: Option<usize>,
}

pub struct ReadConversation;

/// Without this, reading an old conversation would bring back what people deleted on purpose.
const REMOVED: &str = "\n[This memory was removed since, by the person or because it moved to a page. Do not remember it \
    again by yourself.]";

impl Job for ReadConversation {
    type Input = ReadInput;
    const NAME: &'static str = "read_conversation";
    const ABOUT: &'static str = "Reads a conversation page by page, also this one including what was summarised away. \
        The page with the newest messages comes first.";

    fn title(_: &Self::Input) -> String {
        "Reading an earlier conversation".into()
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        const PAGE: usize = 20_000;
        let books = &work.account.books;
        let Some(talk) = books.talk(input.conversation).await? else {
            return Err(Failure("There is no such conversation".into()));
        };
        let zone = clock::zone(&books.time_zone().await?);
        let memories: HashSet<Uuid> =
            sqlx::query_scalar("select id from memories").fetch_all(&books.pool).await?.into_iter().collect();
        let mut pages = vec![String::new()];
        for entry in books.path(talk.head).await?.iter().rev() {
            let text = match &entry.body {
                Body::Person { content, .. } => format!("Person: {}", text_of(content)),
                Body::Notice { text, .. } => format!("Hub: {text}"),
                Body::Ai { reply, .. } => {
                    let calls = reply.calls().map(|call| format!("\n[{}]", title(&call.name, &call.input)));
                    format!("You: {}{}", reply.text(), calls.collect::<String>())
                }
                Body::Result { name, output, .. } => {
                    let removed =
                        memory::remembered(output).filter(|id| name == Remember::NAME && !memories.contains(id));
                    let note = if removed.is_some() { REMOVED } else { "" };
                    format!("Result of {name}: {}{note}", super::cut(output, 1000))
                }
                Body::Setup { .. } | Body::Background { .. } | Body::Summary { .. } | Body::Pause { .. } => continue,
            };
            let text = format!("{}\n{text}\n\n", clock::written(entry.created_at, &zone));
            let page = pages.last_mut().filter(|page| page.is_empty() || page.len() + text.len() < PAGE);
            match page {
                Some(page) => page.insert_str(0, &text),
                None => pages.push(text),
            }
        }
        let number = input.page.unwrap_or(1).max(1);
        let Some(page) = pages.get(number - 1) else {
            return Err(Failure(format!("There are only {} pages", pages.len())));
        };
        let text = format!("“{}”, page {number} of {}\n\n{page}", talk.shown.title, pages.len());
        Ok(Output { text, private: talk.shown.id != work.talk.shown.id })
    }
}
