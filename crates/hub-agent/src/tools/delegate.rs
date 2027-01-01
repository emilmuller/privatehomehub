use hub_protocol::ai::AiEffort;
use schemars::JsonSchema;
use serde::Deserialize;

use super::{Failure, Job, Output, Work, computer, is_helper};
use crate::{
    books::Talk,
    helpers::{self, Order},
    timer,
};

/// So much is given away at once.
const MOST_THINGS: usize = 20;

#[derive(Deserialize, JsonSchema)]
pub struct DelegateInput {
    /// What the helper is about, in a few words. With the title of one that you started here before, that one gets the
    /// task, and still knows what it did.
    title: String,
    /// Everything the helper needs to know. It cannot see this conversation, so give it the goal, what is known
    /// already and what its answer should contain.
    task: String,
    /// True if it should begin with everything that you know here. Then `task` only says what to do. For work that would take
    /// long to explain.
    #[serde(default)]
    knows_all: bool,
    /// The name of another model than yours. Leave it out unless there is a clear reason.
    model: Option<String>,
    /// How hard it thinks, if not as hard as you do.
    effort: Option<HowHard>,
    /// The name of the computer that it works on, if not on yours. It has a folder of its own there.
    computer: Option<String>,
}

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HowHard {
    Low,
    Medium,
    High,
    Highest,
}

impl From<HowHard> for AiEffort {
    fn from(how: HowHard) -> Self {
        match how {
            HowHard::Low => Self::Low,
            HowHard::Medium => Self::Medium,
            HowHard::High => Self::High,
            HowHard::Highest => Self::Highest,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct HandOverInput {
    /// The things to give away, each to a conversation of its own, while you go on with the rest.
    things: Vec<Matter>,
}

#[derive(Deserialize, JsonSchema)]
pub struct Matter {
    /// What it is, in a few words, such as "Kim asks about Friday".
    title: String,
    /// What it is and what is known about it, with its ids, and nothing about the others. Their words and the instructions of
    /// the task are known there, and whoever does it decides how, so add no steps and no questions.
    what: String,
}

/// One time of a task can bring several things, such as three mails. What has to wait for somebody goes on by itself, so that a
/// question about one of them holds up nothing else.
pub struct HandOver;

impl Job for HandOver {
    type Input = HandOverInput;
    const NAME: &'static str = "hand_over";
    const ABOUT: &'static str = "Gives single things of this task to conversations of their own. Use it when several things \
        came at once and one of them has to wait for the person, so that it does not hold up the rest.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        input.things.iter().map(|thing| thing.title.as_str()).collect::<Vec<_>>().join(", ")
    }

    /// Whatever was given away once is not given away again.
    fn is_offered(talk: &Talk) -> bool {
        talk.shown.task.is_some() && talk.shown.calls.is_empty() && talk.source.is_none()
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        let task = work.task().ok_or_else(|| Failure("There is no task any more".into()))?;
        let count = input.things.len();
        if count == 0 {
            return Err(Failure("Say what to give away".into()));
        }
        for thing in input.things.into_iter().take(MOST_THINGS) {
            timer::give_away(account, task, &thing.title, &thing.what, work.secrecy()).await?;
        }
        let left = match count.saturating_sub(MOST_THINGS) {
            0 => String::new(),
            left => format!(" The last {left} were too many at once, so give them away next."),
        };
        Ok(format!("That is taken care of now, so leave it alone here.{left}").into())
    }
}

pub struct Delegate;

impl Job for Delegate {
    type Input = DelegateInput;
    const NAME: &'static str = "delegate";
    const ABOUT: &'static str = "Gives a part of the work to a helper with the same tools. Several helpers work at \
        the same time. You go on right away, and each answer arrives here automatically when the helper is done. Good for \
        independent parts of a big task and for reading a lot to find a little. Do small things yourself.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        format!("Asking the helper “{}”", input.title)
    }

    fn is_offered(talk: &Talk) -> bool {
        !is_helper(talk)
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let DelegateInput { title, task, knows_all, model, effort, computer } = input;
        let project = work.talk.shown.project;
        let computer = computer::named(work, computer.as_deref()).await?;
        let order = Order { title, task, knows_all, project, model, effort: effort.map(Into::into), computer };
        Ok(helpers::give(work, order).await?.into())
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct HomeInput {
    /// What it is about, in a few words.
    title: String,
    /// What you want to know or have done, with everything that is needed for it. The helper cannot see this
    /// conversation or the folder.
    task: String,
}

/// For work in a folder, where the tools of the home would be in the way.
pub struct AskHome;

impl Job for AskHome {
    type Input = HomeInput;
    const NAME: &'static str = "ask_home";
    const ABOUT: &'static str = "Gives a task to a helper who has the rest of the hub: the calendar, the photos, files \
        and documents of the family, their lists and data, their chats, earlier conversations, plans for later, and \
        screens in the app. You go on right away, and the answer arrives here automatically.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        format!("Asking the helper “{}”", input.title)
    }

    fn is_offered(talk: &Talk) -> bool {
        !is_helper(talk) && talk.is_in_a_folder
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        // Not in the project either, because that is where the folder comes from.
        let HomeInput { title, task } = input;
        let order = Order { title, task, knows_all: false, project: None, model: None, effort: None, computer: None };
        Ok(helpers::give(work, order).await?.into())
    }
}
