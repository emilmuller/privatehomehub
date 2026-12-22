use hub_protocol::ai::WaitsFor;
use schemars::JsonSchema;
use serde::Deserialize;

use super::{Failure, Job, Output, Work, is_helper};
use crate::books::Talk;

#[derive(Deserialize, JsonSchema)]
pub struct NotifyInput {
    /// The news in a few words.
    title: String,
    /// What the person needs to know, in one to three sentences.
    text: String,
    /// True only if it cannot wait until they look at their phone anyway.
    #[serde(default)]
    urgent: bool,
}

pub struct Notify;

impl Job for Notify {
    type Input = NotifyInput;
    const NAME: &'static str = "notify";
    const ABOUT: &'static str = "Sends the person a notification on all their devices. Use it when something they are \
        waiting for has happened or needs them while they are not in this conversation. Do not use it to say that \
        nothing happened.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        format!("Letting you know: {}", input.title)
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        work.account.notify(Some(work.talk.shown.id), &input.title, &input.text, input.urgent).await?;
        Ok("Sent.".into())
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct AskInput {
    /// One question that can be understood on its own.
    question: String,
    /// Answers to choose from, if there are some obvious ones. The person can always write something else.
    #[serde(default)]
    choices: Vec<String>,
}

pub struct AskPerson;

impl Job for AskPerson {
    type Input = AskInput;
    const NAME: &'static str = "ask_person";
    const ABOUT: &'static str = "Asks the person something and waits for the answer, which can take hours. Only for \
        decisions that are really theirs. If you can find it out or choose something sensible yourself, do that.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        input.question.clone()
    }

    fn is_offered(talk: &Talk) -> bool {
        !is_helper(talk)
    }

    fn waits_for(_: &Work, input: &Self::Input) -> Option<WaitsFor> {
        Some(WaitsFor::Question { question: input.question.clone(), choices: input.choices.clone() })
    }

    async fn run(_: &Work, _: Self::Input) -> Result<Output, Failure> {
        Err(Failure("This question has to be asked directly, not from a script".into()))
    }
}
