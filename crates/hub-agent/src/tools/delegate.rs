use hub_protocol::ai::{AiEvent, ConversationKind};
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{CALL, Failure, Job, Output, Work, is_helper};
use crate::{
    books::{Books, NewLetter, Talk},
    timer,
};

const MOST_HELPERS: i64 = 8;

/// So much is given away at once.
const MOST_THINGS: usize = 20;

#[derive(Deserialize, JsonSchema)]
pub struct DelegateInput {
    /// What the helper is about, in a few words.
    title: String,
    /// Everything the helper needs to know. It cannot see this conversation, so give it the goal, what is known
    /// already and what its answer should contain.
    task: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct HandOverInput {
    /// Why, in one sentence.
    why: String,
    /// The things to give away, each to a conversation of its own, while you go on with the rest. Leave it out if all that
    /// is left here is too hard for you.
    #[serde(default)]
    things: Vec<Matter>,
    /// True if nearly every time of this task needs a stronger model, so that it does it right away from now on.
    #[serde(default)]
    every_time: bool,
}

#[derive(Deserialize, JsonSchema)]
pub struct Matter {
    /// What it is, in a few words, such as "Kim asks about Friday".
    title: String,
    /// What it is and what is known about it, with its ids, and nothing about the others. Their words and the instructions of
    /// the task are known there, and whoever does it decides how, so add no steps and no questions.
    what: String,
}

/// Regular work begins with a small model, see [`CreateInput`](super::schedule::CreateInput). It gives away what is too hard for
/// it, one thing at a time, so that a question about one of them holds up nothing else.
pub struct HandOver;

impl Job for HandOver {
    type Input = HandOverInput;
    const NAME: &'static str = "hand_over";
    const ABOUT: &'static str = "Gives single things of this task to conversations of their own, where a strong model does \
        them. Use it as soon as something takes judgement or good writing, when things contradict each other, when a mistake \
        would matter, and when a question to the person would hold up the rest. Without things, a stronger model goes on right \
        here with everything you found.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        match input.things.as_slice() {
            [] => format!("Switching to a stronger model: {}", input.why),
            things => things.iter().map(|thing| thing.title.as_str()).collect::<Vec<_>>().join(", "),
        }
    }

    /// Whatever was given away once is not given away again.
    fn is_offered(talk: &Talk) -> bool {
        talk.shown.task.is_some() && talk.shown.call.is_none()
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        let task = work.task().ok_or_else(|| Failure("There is no task any more".into()))?;
        if input.every_time {
            timer::give_to(account, task, None).await?;
        }
        if !input.things.is_empty() {
            let count = input.things.len();
            for thing in input.things.into_iter().take(MOST_THINGS) {
                timer::give_away(account, task, &thing.title, &thing.what, work.secrecy()).await?;
            }
            let left = match count.saturating_sub(MOST_THINGS) {
                0 => String::new(),
                left => format!(" The last {left} were too many at once, so give them away next."),
            };
            return Ok(format!("Someone else takes care of that now, so leave it alone.{left}").into());
        }
        sqlx::query("update conversations set model = null where id = $1")
            .bind(work.talk.shown.id)
            .execute(&account.books.pool)
            .await?;
        if let Some(talk) = account.books.talk(work.talk.shown.id).await? {
            account.show(talk.shown);
        }
        Ok("You are the stronger model now, so write mail and ask questions yourself. Go on from here, and look again at \
            what does not seem right.".into())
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
        format!("Starting the helper “{}”", input.title)
    }

    fn is_offered(talk: &Talk) -> bool {
        !is_helper(talk)
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        start(work, &input.title, input.task, work.talk.shown.project).await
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
        format!("Starting the helper “{}”", input.title)
    }

    fn is_offered(talk: &Talk) -> bool {
        !is_helper(talk) && talk.shown.computer.is_some()
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        // Not in the project either, because that is where the folder comes from.
        start(work, &input.title, input.task, None).await
    }
}

async fn start(work: &Work, title: &str, task: String, project: Option<Uuid>) -> Result<Output, Failure> {
    let (account, talk) = (&work.account, &work.talk.shown);
    let busy: i64 = sqlx::query_scalar(
        "select count(*) from conversations where kind = 'helper' and state in ('working', 'waiting')",
    )
    .fetch_one(&account.books.pool)
    .await?;
    if busy >= MOST_HELPERS {
        return Err(Failure(format!("{busy} helpers are working already. Wait until one of them is done")));
    }
    let (parent, model) = (Some(&work.talk), talk.model.as_deref());
    let mut helper =
        account.books.new_talk(ConversationKind::Helper, parent, title, model, project, &work.secrecy()).await?;
    if let Ok(call) = CALL.try_with(String::clone) {
        account.books.set_call(helper.shown.id, &call).await?;
        helper.shown.call = Some(call);
    }
    let letter = NewLetter::notice(work.origin, task, work.is_own());
    let id = helper.shown.id;
    Books::post(&mut *account.books.pool.acquire().await?, id, &letter).await?;
    account.emit(AiEvent::Conversation { conversation: helper.shown });
    account.nudge(id);
    Ok(format!("The helper “{title}” has started. Its answer will arrive here.").into())
}
