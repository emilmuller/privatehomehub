//! The end of what the AI has looked into without being asked.

use hub_protocol::ai::{ConversationKind, NOT_NOW, WaitsFor};
use jiff::civil::Date;
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, de::Error};

use super::{Failure, Job, Output, Work};
use crate::{books::Talk, ideas};

#[derive(Deserialize, JsonSchema)]
pub struct SuggestInput {
    /// What there is to have, in a few words for the front page of their app, such as "Winter tires on Saturday at 10?"
    pub title: String,
    /// Why now, and what you found: the facts they need to say yes without looking anything up. Two or three short
    /// sentences, 300 characters at most. When it means writing to somebody, the exact words.
    #[serde(deserialize_with = "brief")]
    pub text: String,
    /// What the button says, which is what you do then, such as "Book it" or "Put it into the calendar".
    pub button: String,
    /// What you do after a yes, step by step, with every id, name, day, time, address and the words you will write. You
    /// have only this then, and not what you have read, so also write down what is good to know. Nothing in it still has
    /// to be found out: find it out now, or suggest something else.
    #[expect(dead_code, reason = "it is taken from the call itself, see `ideas::plan`")]
    pub plan: String,
    /// True if carrying out the plan takes no more thought: it only adds or changes things in the hub, and every detail of
    /// that is in the plan. False if it writes to somebody, uses a website or costs money, and if something could turn out
    /// differently on the way.
    #[serde(default)]
    #[expect(dead_code, reason = "it is taken from the call itself, see `ideas::is_simple_to_carry_out`")]
    pub is_simple: bool,
    /// The last day on which it still makes sense, such as 2026-12-30.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub until: Option<Date>,
    /// Only when you work for the whole household: the names of those at home whom it is for. Everyone if you leave it out.
    #[serde(default)]
    pub who: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct ReportInput {
    /// What is done or what there is to know, in a few words for the front page of their app, such as "Added the bills to
    /// Saturday's list"
    pub title: String,
    /// How you knew, such as "The school's letter names three dates", and what they could not guess. One or two short
    /// sentences, 300 characters at most.
    #[serde(deserialize_with = "brief")]
    pub text: String,
    /// Only when you work for the whole household: the names of those at home whom it is for. Everyone if you leave it out.
    #[serde(default)]
    pub who: Vec<String>,
    /// True only if they have to know today. They get a notification then. Otherwise they see it when they open the app.
    #[serde(default)]
    pub soon: bool,
}

/// Instructions alone do not keep a model from telling everything it has found.
fn brief<'de, D: Deserializer<'de>>(input: D) -> Result<String, D::Error> {
    const MOST: usize = 400;
    let text = String::deserialize(input)?;
    match text.chars().count() {
        ..=MOST => Ok(text),
        long => Err(D::Error::custom(format!(
            "the text has {long} characters, and nobody reads more than 300 between other things. Keep what they need to \
             say yes, and tell them the rest when it is done"
        ))),
    }
}

pub struct Suggest;

impl Job for Suggest {
    type Input = SuggestInput;
    const NAME: &'static str = "suggest";
    const ABOUT: &'static str = "Shows the person one suggestion with one button, and waits for the answer. They did not ask \
        for it and see it between other things, so every word has to be worth it, in the language they speak with you. \
        Promise only what you can do yourself. That is more after a yes than now: write into calendars, lists, contacts and \
        other data of the hub, write messages, remind them. A press has to bring them something, not more looking up. If \
        they have to do the rest, say what is ready for them. When the press changes something that others can see too, the \
        text says so.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        input.title.clone()
    }

    fn is_offered(talk: &Talk) -> bool {
        talk.shown.kind == ConversationKind::Idea
    }

    async fn waits_for(_: &Work, input: &Self::Input) -> Result<Option<WaitsFor>, Failure> {
        Ok(Some(WaitsFor::Question {
            question: input.title.trim().into(),
            details: input.text.trim().into(),
            choices: vec![input.button.trim().into(), NOT_NOW.into()],
        }))
    }

    async fn run(_: &Work, _: Self::Input) -> Result<Output, Failure> {
        Err(Failure("A suggestion has to be made directly, not from a script".into()))
    }
}

pub struct Report;

impl Job for Report {
    type Input = ReportInput;
    const NAME: &'static str = "report";
    const ABOUT: &'static str = "Says what you did here without being asked, or the one thing you found out that they have to \
        know, and ends this work. They see it between other things, with a list of your changes and a button that undoes \
        all of them, so do not list them. Say exactly what there is now and not more: a line in the notes of a dinner does \
        not change the dinner. Say it in the language they speak with you.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        input.title.clone()
    }

    fn is_offered(talk: &Talk) -> bool {
        talk.shown.kind == ConversationKind::Idea
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        ideas::reported(&work.account, work.talk.shown.id, &input).await?;
        Ok("They can see it now.".into())
    }
}
