use hub_protocol::Audience;
use hub_wiki::{For, NewMemo};
use jiff::Timestamp;
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{Failure, Job, Output, Place, Request, Work, sharing};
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
    /// Who may know it. Only the people of this conversation when left out.
    #[serde(default)]
    visible_to: Option<Place>,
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
        asked. One fact for each call. It is not for lists, appointments and other data, which belong in a database, not for \
        what belongs on the page of someone at home, such as a personal number or a shoe size (facts.add in use_hub), nor \
        for what you found out or think yourself.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        format!("Saving to memory{}: {}", Place::for_whom(input.visible_to.as_ref()), input.text)
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let spot = match &input.visible_to {
            Some(place) if !work.account.is_the_whole_home() => place.find(&work.account).await?,
            _ => return Ok(None),
        };
        sharing(work, &[spot], |who| format!("Share this with {who}?"), input.text.clone()).await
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
        let whose = match &input.visible_to {
            Some(place) if !work.is_tidying() => match place.find(account).await?.made(account).await? {
                Audience::Home if account.shelf_of_the_home().is_some() => vec![FOR_THE_HOME],
                Audience::Circle(group) => vec![For { whose: hub_index::Audience::Own(group), private: false }],
                Audience::Home | Audience::Private => account.who_keeps_it(is_private),
            },
            _ => account.who_keeps_it(is_private),
        };
        let kept = account.hub.wikis.remember(memo, &whose, &account.zone().await?).await?;
        if let Some(question) = input.answers {
            for shelf in account.shelves(&work.secrecy()).await? {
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
        let known = work.account.memo(input.id).await?;
        let (memo, secrecy) = known.ok_or_else(|| Failure("There is no such memo".into()))?;
        work.account.hub.wikis.forget_memo(memo.id).await?;
        Ok(Output::new("Removed from memory.", secrecy))
    }
}
