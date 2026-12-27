use hub_protocol::ai::{Viewers, WaitsFor};
use schemars::JsonSchema;
use serde::Deserialize;

use super::{Failure, Job, Output, Place, Spot, Work, is_helper, stranger};
use crate::{books::Talk, handling};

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
        let (account, talk) = (&work.account, work.talk.shown.id);
        let Some(reason) = handling::of(account, talk).await? else {
            account.notify(Some(talk), &input.title, &input.text, input.urgent).await?;
            return Ok("Sent.".into());
        };
        // Each thing that comes in interrupts them at most once.
        let has_told: bool =
            sqlx::query_scalar("select exists (select from notifications where conversation_id = $1 and not repeats)")
                .bind(reason.talk)
                .fetch_one(&account.books.pool)
                .await?;
        if has_told {
            return Err(Failure("They have been notified about this already. The rest is in their list".into()));
        }
        account.notify_about(Some(reason.talk), reason.came, &input.title, &input.text, input.urgent).await?;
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
    fn question(input: &AskInput, details: String) -> Option<WaitsFor> {
        Some(WaitsFor::Question { question: input.question.clone(), details, choices: input.choices.clone() })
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

    async fn waits_for(work: &Work, input: &Self::Input) -> Result<Option<WaitsFor>, Failure> {
        let why = match work.talk.from_outside {
            true => stranger::why_it_asks(&work.account, work.talk.shown.id).await?,
            false => String::new(),
        };
        Ok(Self::question(input, why))
    }

    async fn run(_: &Work, _: Self::Input) -> Result<Output, Failure> {
        Err(Failure("This question has to be asked directly, not from a script".into()))
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct WhoSeesInput {
    /// A short question that names the thing and not what is in it, such as "Who can see Leo's personal number?"
    question: String,
    /// Why you are not sure, in one sentence for the person.
    why: String,
    /// Who should see it as far as you can tell.
    best: Place,
    /// Who else it could be for. The person can always choose others.
    #[serde(default)]
    #[schemars(with = "Vec<String>")]
    others: Vec<Place>,
}

/// Asks who may see something before the AI writes it down.
pub struct AskWhoSees;

impl AskWhoSees {
    /// More than these are no help.
    const MOST: usize = 4;

    /// What the AI hears once they have chosen.
    pub async fn answered(work: &Work, viewers: Viewers) -> Result<String, Failure> {
        let spot = match viewers {
            Viewers::Audience(audience) => Spot::There(audience),
            Viewers::Chosen(chosen) => Spot::New(chosen),
        };
        let who = spot.who(&work.account).await?;
        // The place has to be there to be told apart from another group with some of the same people.
        spot.made(&work.account).await?;
        Ok(format!(
            "The person chose who can see it: {who}. If that says how they want such things in general, remember it, so \
             that you need not ask again."
        ))
    }
}

impl Job for AskWhoSees {
    type Input = WhoSeesInput;
    const NAME: &'static str = "ask_who_sees";
    const ABOUT: &'static str = "Asks the person who can see something that you are about to save, and waits for the \
        answer. For something personal when you cannot tell from what they said, from what you remember or from what is \
        usual here. Ask once for all that belongs together. What they choose is their yes, so save it there without \
        another question.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        input.question.clone()
    }

    fn is_offered(talk: &Talk) -> bool {
        // Their answer counts for whatever is saved next, and a stranger may have chosen that. What such work shares asks
        // each time, with everything that others would see.
        !is_helper(talk) && !talk.from_outside
    }

    async fn waits_for(work: &Work, input: &Self::Input) -> Result<Option<WaitsFor>, Failure> {
        let mut choices: Vec<Viewers> = Vec::new();
        for place in std::iter::once(&input.best).chain(&input.others) {
            let viewers = match place.find(&work.account).await? {
                Spot::There(audience) => Viewers::Audience(audience),
                Spot::New(chosen) => Viewers::Chosen(chosen),
            };
            if !choices.contains(&viewers) {
                choices.push(viewers);
            }
        }
        choices.truncate(Self::MOST);
        let (question, details) = (input.question.clone(), input.why.clone());
        Ok(Some(WaitsFor::WhoSees { question, details, choices }))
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
        Ok(AskPerson::question(input, String::new()))
    }

    async fn run(_: &Work, _: Self::Input) -> Result<Output, Failure> {
        Err(Failure("Only the hub can ask this".into()))
    }
}
