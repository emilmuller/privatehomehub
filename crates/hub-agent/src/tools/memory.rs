use hub_protocol::ai::AiEvent;
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{Failure, Job, Output, Work};
use crate::search;

#[derive(Deserialize, JsonSchema)]
pub struct RememberInput {
    /// One fact, understandable without this conversation, such as "Anna is allergic to nuts".
    text: String,
}

pub struct Remember;

impl Job for Remember {
    type Input = RememberInput;
    const NAME: &'static str = "remember";
    const ABOUT: &'static str = "Remembers something about the person or their wishes for all later conversations. \
        Use it when they ask for it and for facts and preferences that will matter again. Only the person and you can \
        see it. Data such as lists and appointments belongs in a database instead.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        format!("Remembering: {}", input.text)
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let id: Uuid = sqlx::query_scalar("insert into memories (text, private) values ($1, $2) returning id")
            .bind(&input.text)
            .bind(work.is_private())
            .fetch_one(&work.account.books.pool)
            .await?;
        work.account.emit(AiEvent::MemoriesChanged);
        work.account.index_soon();
        Ok(format!("{REMEMBERED}{id}").into())
    }
}

const REMEMBERED: &str = "Remembered as ";

/// The memory that an earlier result is about.
pub fn remembered(output: &str) -> Option<Uuid> {
    output.strip_prefix(REMEMBERED)?.parse().ok()
}

#[derive(Deserialize, JsonSchema)]
pub struct RecallInput {
    /// What it is about, in a few words.
    query: String,
}

pub struct Recall;

impl Job for Recall {
    type Input = RecallInput;
    const NAME: &'static str = "recall";
    const ABOUT: &'static str = "Searches everything you know: your pages and what you remembered in all \
        conversations.";

    fn title(_: &Self::Input) -> String {
        "Trying to remember".into()
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        let pages = search::pages(account, &input.query, work.is_private(), 8).await?;
        let memories = search::memories(account, &input.query, 20).await?;
        if pages.is_empty() && memories.is_empty() {
            return Ok("Nothing found. search_conversations looks through what was said.".into());
        }
        let private = pages.iter().any(|(page, _)| page.private) || memories.iter().any(|memory| memory.private);
        let mut text = String::new();
        for (page, part) in pages {
            text.push_str(&format!("# Page “{}”: {}\n{part}\n\n", page.name, page.about));
        }
        if !memories.is_empty() {
            text.push_str("# Memories\n");
        }
        for memory in memories {
            text.push_str(&format!("- {} ({})\n", memory.text, memory.id));
        }
        Ok(Output { text, private })
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct ForgetInput {
    /// The id shown by recall and remember.
    id: Uuid,
}

pub struct Forget;

impl Job for Forget {
    type Input = ForgetInput;
    const NAME: &'static str = "forget";
    const ABOUT: &'static str = "Forgets something you remembered, because it is no longer true or the person asked.";
    const CHANGES: bool = true;

    fn title(_: &Self::Input) -> String {
        "Forgetting something".into()
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let done =
            sqlx::query("delete from memories where id = $1").bind(input.id).execute(&work.account.books.pool).await?;
        work.account.emit(AiEvent::MemoriesChanged);
        Ok(if done.rows_affected() == 0 { "There is no such memory." } else { "Forgotten." }.into())
    }
}
