use hub_wiki::NewMemo;
use jiff::Timestamp;
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{Failure, Job, Output, Request, Work, sharing};
use crate::{
    account::WorksFor,
    knowledge::{FOR_THE_HOME, name_of, who_said},
};

#[derive(Deserialize, JsonSchema)]
pub struct RememberInput {
    /// One fact in one sentence that says everything by itself, such as "Anna is allergic to nuts". Names instead of I
    /// and she. Numbers and days as they were said.
    text: String,
    /// The words of the person that say so, copied exactly from their message.
    #[serde(default)]
    quote: String,
    /// True for what everybody at home may know. Otherwise only the people of this conversation do.
    #[serde(default)]
    for_everybody: bool,
    /// The id of the open question that this answers, if there is one.
    #[serde(default)]
    answers: Option<Uuid>,
}

pub struct Remember;

impl Job for Remember {
    type Input = RememberInput;
    const NAME: &'static str = "remember";
    const ABOUT: &'static str = "Keeps something that a person said for all later conversations, with their words as the \
        source: facts, wishes, habits, plans and decisions that will matter again. Do that right away and without being \
        asked. One fact for each call. It is not for lists, appointments and other data, which belong in a database, nor \
        for what you found out or think yourself.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        format!("Saving to memory: {}", input.text)
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let needs_it = input.for_everybody && !work.account.is_the_whole_home();
        Ok(needs_it.then(|| sharing(work, "Share this with everyone at home?", input.text.clone())).flatten())
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        let is_private = work.is_private();
        let said = if work.is_elsewhere() {
            // What was said in the app of somebody else is not written down here. That app says so for the person.
            let WorksFor::Person { user, person } = account.works_for else { return Err(Failure("Not here".into())) };
            NewMemo {
                text: String::new(),
                quote: if input.quote.trim().is_empty() { input.text.clone() } else { input.quote },
                by: Some(user),
                by_name: name_of(account, person).await?,
                at: Timestamp::now(),
                origin: None,
                also_from: Vec::new(),
                outside: false,
            }
        } else {
            let said = who_said(account, work.talk.shown.id, is_private, &input.quote).await?;
            said.ok_or_else(|| {
                Failure(
                    "Nobody has said that. Copy the words from a message of the person, without changing or leaving out \
                     any of them. What you found elsewhere goes on a page, with that as its source"
                        .into(),
                )
            })?
        };
        let memo = NewMemo { text: input.text, ..said };
        let whose = match input.for_everybody && account.shelf_of_the_home().is_some() && !work.is_tidying() {
            true => vec![FOR_THE_HOME],
            false => account.who_keeps_it(is_private),
        };
        let kept = account.hub.wikis.remember(memo, &whose, &account.zone().await?).await?;
        if let Some(question) = input.answers {
            for shelf in account.shelves(is_private).await? {
                // It may be one of the other wiki, or settled already.
                let _ = shelf.wiki.settle_question(question).await;
            }
        }
        Ok(format!("{REMEMBERED}{}", kept.id).into())
    }
}

const REMEMBERED: &str = "Remembered as ";

/// The memo that an earlier result is about.
pub fn remembered(output: &str) -> Option<Uuid> {
    output.strip_prefix(REMEMBERED)?.parse().ok()
}

#[derive(Deserialize, JsonSchema)]
pub struct ForgetInput {
    /// The id of a memo, as search, read_page and remember show it.
    id: Uuid,
}

pub struct Forget;

impl Job for Forget {
    type Input = ForgetInput;
    const NAME: &'static str = "forget";
    const ABOUT: &'static str = "Removes a memo, with everything in the wiki that rests on it, because the person asked \
        for that or it was never true. When something has changed, remember what is true now instead.";
    const CHANGES: bool = true;

    fn title(_: &Self::Input) -> String {
        "Removing something from memory".into()
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let memo = work.account.memo(input.id).await?.ok_or_else(|| Failure("There is no such memo".into()))?;
        work.account.hub.wikis.forget_memo(memo.id).await?;
        Ok(Output { text: "Removed from memory.".into(), private: memo.private })
    }
}
