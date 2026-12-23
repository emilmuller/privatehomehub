use hub_protocol::ai::{AiEvent, ConversationKind};
use schemars::JsonSchema;
use serde::Deserialize;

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

pub struct Delegate;

impl Job for Delegate {
    type Input = DelegateInput;
    const NAME: &'static str = "delegate";
    const ABOUT: &'static str = "Gives a part of the work to a helper with the same tools. Several helpers work at \
        the same time. You go on right away, and each answer arrives here by itself when the helper is done. Good for \
        independent parts of a big task and for reading a lot to find a little. Do small things yourself.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        format!("Helper: {}", input.title)
    }

    fn is_offered(talk: &Talk) -> bool {
        !is_helper(talk)
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let (account, talk) = (&work.account, &work.talk.shown);
        let busy: i64 = sqlx::query_scalar(
            "select count(*) from conversations where kind = 'helper' and state in ('working', 'waiting')",
        )
        .fetch_one(&account.books.pool)
        .await?;
        if busy >= MOST_HELPERS {
            return Err(Failure(format!("{busy} helpers are working already. Wait until one of them is done")));
        }
        let parent = Some(&work.talk);
        let (model, computer) = (talk.model.as_deref(), talk.computer.as_ref());
        let mut helper = account
            .books
            .new_talk(ConversationKind::Helper, parent, &input.title, model, computer, work.is_private())
            .await?;
        if let Ok(call) = CALL.try_with(String::clone) {
            account.books.set_call(helper.shown.id, &call).await?;
            helper.shown.call = Some(call);
        }
        let letter = NewLetter::notice(work.origin, input.task, work.is_private());
        let id = helper.shown.id;
        Books::post(&mut *account.books.pool.acquire().await?, id, &letter).await?;
        account.emit(AiEvent::Conversation { conversation: helper.shown });
        account.nudge(id);
        Ok(format!("The helper “{}” has started. Its answer will arrive here.", input.title).into())
    }
}
