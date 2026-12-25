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
    clock, recorder,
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
const REMOVED: &str = "\n[This was removed since. Do not remember it again on your own.]";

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
        if !talk.secrecy.is_open() && work.is_tidying() && !work.is_private() {
            return Err(Failure("That conversation is private and has its own turn".into()));
        }
        recorder::about([&*talk.shown.title]);
        let zone = work.account.zone().await?;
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
                    let note = match memory::remembered(output).filter(|_| name == Remember::NAME) {
                        Some(memo) if work.account.memo(memo).await?.is_none() => REMOVED,
                        _ => "",
                    };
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
        let is_another = talk.shown.id != work.talk.shown.id && !work.is_tidying();
        Ok(Output::new(text, talk.secrecy.and(is_another.into())))
    }
}
