use hub_protocol::ai::{AiEvent, ConversationKind};
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{CALL, Failure, Job, Output, Work, is_helper};
use crate::books::{Books, NewLetter, Talk};

const MOST_HELPERS: i64 = 8;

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
    /// What is too hard, in one sentence.
    why: String,
}

/// Regular work begins with a small model, see [`CreateInput`](super::schedule::CreateInput).
pub struct HandOver;

impl Job for HandOver {
    type Input = HandOverInput;
    const NAME: &'static str = "hand_over";
    const ABOUT: &'static str = "Gives this work to a stronger model, which goes on right here with everything you found, now \
        and every other time. Use it as soon as you are not sure that you can do this well: when it takes judgement, when \
        things contradict each other, when something keeps failing, or when a mistake would matter.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        format!("Switching to a stronger model: {}", input.why)
    }

    async fn run(work: &Work, _: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        sqlx::query("update conversations set model = null where id = $1")
            .bind(work.talk.shown.id)
            .execute(&account.books.pool)
            .await?;
        if let Some(talk) = account.books.talk(work.talk.shown.id).await? {
            account.show(talk.shown);
        }
        Ok("You are the stronger model now. Go on from here, and look again at what does not seem right.".into())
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
        format!("Helper: {}", input.title)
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
        format!("Helper: {}", input.title)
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
        account.books.new_talk(ConversationKind::Helper, parent, title, model, project, work.is_private()).await?;
    if let Ok(call) = CALL.try_with(String::clone) {
        account.books.set_call(helper.shown.id, &call).await?;
        helper.shown.call = Some(call);
    }
    let letter = NewLetter::notice(work.origin, task, work.is_private());
    let id = helper.shown.id;
    Books::post(&mut *account.books.pool.acquire().await?, id, &letter).await?;
    account.emit(AiEvent::Conversation { conversation: helper.shown });
    account.nudge(id);
    Ok(format!("The helper “{title}” has started. Its answer will arrive here.").into())
}
