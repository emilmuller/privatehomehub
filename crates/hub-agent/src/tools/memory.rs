use hub_home::Asking;
use hub_protocol::Audience;
use hub_wiki::{For, NewMemo};
use jiff::Timestamp;
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{Failure, Job, Output, Place, Request, Spot, Work, sharing};
use crate::{
    account::WorksFor,
    instructions, keys,
    knowledge::{FOR_THE_HOME, name_of, who_said},
};

#[derive(Deserialize, JsonSchema)]
pub struct RememberInput {
    /// One sentence that says everything by itself, with names instead of I and she.
    text: String,
    /// Their words that say so, copied exactly.
    quote: String,
    /// Who may know it. Only the people of this conversation when left out.
    #[serde(default)]
    visible_to: Option<Place>,
    /// The id of the open question that this answers, if there is one.
    #[serde(default)]
    answers: Option<Uuid>,
    /// Only for what you should do from now on, as an order to you: what it is about, such as “mail”, the address of one
    /// mail account, “automations” for how you write those, “project/” and the id of a project, or “everything” if
    /// nothing else fits. What is about automations is for everyone at home, unless visible_to says private.
    #[serde(default)]
    applies_to: Option<String>,
}

/// Who can see it: whoever has what it applies to, such as a group with its project, and otherwise those that the AI
/// chose. Nothing if that is only who is there.
async fn spot(work: &Work, input: &RememberInput) -> Result<Option<Spot>, Failure> {
    if let Some(words) = &input.applies_to
        && let Some(topic) = instructions::topic_of(&work.account, words).await
        && !(topic.is_in_every_wiki && input.visible_to.is_some())
    {
        return Ok(Some(topic.audience.into()));
    }
    match &input.visible_to {
        Some(place) if !work.is_tidying() => Ok(Some(place.find(&work.account).await?)),
        _ => Ok(None),
    }
}

pub struct Remember;

impl Job for Remember {
    type Input = RememberInput;
    const NAME: &'static str = "remember";
    const ABOUT: &'static str = "Keeps a fact, wish, habit, plan or decision that a person told you and that will matter again, one \
        for each call. Not for appointments, lists and other data, not for a detail of someone or something that \
        people look up (save_field), not for passwords, codes and the numbers of cards, and not for what you found \
        out or think yourself.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        let what = if input.applies_to.is_some() { "Adding an instruction" } else { "Saving to memory" };
        format!("{what}{}: {}", Place::for_whom(input.visible_to.as_ref()), input.text)
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let Some(spot) = spot(work, input).await?.filter(|_| !work.account.is_the_whole_home()) else {
            return Ok(None);
        };
        sharing(work, &[spot], |who| format!("Share this with {who}?"), input.text.clone()).await
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        keys::keep_none(account, &[&input.text]).await?;
        let is_private = work.is_private();
        let place = match spot(work, &input).await? {
            Some(spot) => Some(spot.made(account).await?),
            None => None,
        };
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
        let whose = match place {
            Some(Audience::Home) if account.shelf_of_the_home().is_some() => vec![FOR_THE_HOME],
            Some(Audience::Circle(group)) => vec![For { whose: hub_index::Audience::Own(group), private: false }],
            _ => account.who_keeps_it(is_private),
        };
        let instruction = match input.applies_to {
            Some(words) => {
                let shelf = match place {
                    Some(Audience::Home) => account.shelf_of_the_home(),
                    Some(Audience::Circle(group)) => Some(account.shelf_of_a_group(group).await?),
                    _ => None,
                };
                let shelf = match shelf {
                    Some(shelf) => shelf,
                    None => account.own_shelf(is_private).await?,
                };
                Some((instructions::may_add(work, &shelf, &words, &said).await?, shelf))
            }
            None => None,
        };
        let memo = NewMemo { text: input.text, ..said };
        let words = memo.text.clone();
        let kept = account.hub.wikis.remember(memo, &whose, &account.zone().await?).await?;
        if let Some((applies_to, shelf)) = instruction {
            shelf.wiki.instruct_as_said(&applies_to, &words, kept.id).await?;
        }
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
    /// The id of a memo, as search, open and remember show it.
    id: Uuid,
}

pub struct Forget;

impl Job for Forget {
    type Input = ForgetInput;
    const NAME: &'static str = "forget";
    const ABOUT: &'static str = "Deletes a memo, with everything in the wiki and the tables that only rests on it, because \
        the person asked for that or it was never true. changes.undo restores it for 30 days. When something has changed, \
        remember what is true now instead.";
    const CHANGES: bool = true;

    fn title(_: &Self::Input) -> String {
        "Removing something from memory".into()
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let known = work.account.memo(input.id).await?;
        let (memo, secrecy) = known.ok_or_else(|| Failure("There is no such memo".into()))?;
        let wikis = &work.account.hub.wikis;
        match work.account.works_for {
            WorksFor::Person { user, person } => wikis.delete_everywhere(Asking { user, person }, memo.id).await?,
            // Everybody there can see what was said, and the note about it goes away in the chat.
            WorksFor::Chat(_) | WorksFor::Home | WorksFor::Group(_) => wikis.forget_memo(memo.id).await?,
        }
        Ok(Output::new("Removed from memory.", secrecy))
    }
}
