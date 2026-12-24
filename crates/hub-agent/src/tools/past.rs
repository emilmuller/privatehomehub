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
    clock,
};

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
        let zone = clock::zone(&work.account.time_zone().await?);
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
