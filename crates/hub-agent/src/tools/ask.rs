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
        format!("Notifying you: {}", input.title)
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

impl AskPerson {
    fn question(input: &AskInput) -> Option<WaitsFor> {
        Some(WaitsFor::Question {
            question: input.question.clone(),
            details: String::new(),
            choices: input.choices.clone(),
        })
    }
}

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

    async fn waits_for(_: &Work, input: &Self::Input) -> Result<Option<WaitsFor>, Failure> {
        Ok(Self::question(input))
    }

    async fn run(_: &Work, _: Self::Input) -> Result<Output, Failure> {
        Err(Failure("This question has to be asked directly, not from a script".into()))
    }
}

/// Asks somebody for another person at home. Only the hub makes this call, in [`Post::pass_on`](crate::post::Post::pass_on).
pub struct AnswerFor;

impl AnswerFor {
    /// How the result begins once the answer is on its way, so that nobody has to say anything about it.
    const PASSED_ON: &str = "Passed on to ";

    pub async fn take(work: &Work, answer: &str) -> Result<String, Failure> {
        let (name, still_waits) = work.account.hub.post.answer(&work.account, work.talk.shown.id, answer).await?;
        let late = if still_waits { "" } else { ", who no longer needs it" };
        Ok(format!("{}{name}{late}: {answer}", Self::PASSED_ON))
    }

    pub fn is_passed_on(name: &str, output: &str) -> bool {
        name == Self::NAME && output.starts_with(Self::PASSED_ON)
    }
}

impl Job for AnswerFor {
    type Input = AskInput;
    const NAME: &'static str = "answer_for";
    const ABOUT: &'static str = "Asks the person something for someone else at home.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        input.question.clone()
    }

    fn is_offered(_: &Talk) -> bool {
        false
    }

    async fn waits_for(_: &Work, input: &Self::Input) -> Result<Option<WaitsFor>, Failure> {
        Ok(AskPerson::question(input))
    }

    async fn run(_: &Work, _: Self::Input) -> Result<Output, Failure> {
        Err(Failure("Only the hub can ask this".into()))
    }
}
