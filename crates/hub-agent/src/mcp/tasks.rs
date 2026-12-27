//! What another app hands to the hub's own AI, as a task of the Model Context Protocol. The app has something to hold on
//! to at once, looks how far it is whenever it likes, and can ask its person what the AI wants to know.
//!
//! The conversation is the task. So it is there for as long as that is, and the person can go on with it in the hub's app.

use std::sync::Arc;

use hub_protocol::ai::{Answer, WaitsFor};
use rmcp::{
    ErrorData, RoleServer,
    model::{
        CallToolResult, ContentBlock, CreateTaskResult, DetailedTask, ElicitRequest, ElicitRequestParams, ElicitResult,
        ElicitationAction, ElicitationSchema, EnumSchema, InputRequest, InputResponses, JsonObject,
        PrimitiveSchemaDefinition, StringSchema, Task, TaskPayload, TaskStatus,
    },
    service::RequestContext,
};
use serde_json::Value;
use uuid::Uuid;

use crate::{
    account::Account,
    books::{RunState, StoredCall, Talk},
    chat::{self, Outcome},
};

/// How often an app looks how far a task is, in milliseconds.
const LOOKS_EVERY: u64 = 2_000;

/// The fields of a question. Any text is an answer to it, and the choices are only suggestions.
const CHOICE: &str = "choice";
const ANSWER: &str = "answer";

/// Whether an app can hold on to a task instead of waiting for the answer.
pub fn knows_tasks(context: &RequestContext<RoleServer>) -> bool {
    context.client_capabilities().is_some_and(|app| app.supports_tasks())
}

fn can_ask(context: &RequestContext<RoleServer>) -> bool {
    context.client_capabilities().and_then(|app| app.elicitation).is_some_and(|asks| asks.supports_form())
}

/// The conversation behind a task.
pub async fn find(account: &Account, id: &str) -> Result<Talk, ErrorData> {
    let unknown = || ErrorData::invalid_params("There is no such task", None);
    let id: Uuid = id.parse().map_err(|_| unknown())?;
    account.books.talk(id).await.map_err(failed)?.ok_or_else(unknown)
}

pub fn failed(error: impl std::fmt::Display) -> ErrorData {
    tracing::error!("A task of another app failed: {error:#}");
    ErrorData::internal_error("Something went wrong in the hub", None)
}

fn task(talk: &Talk) -> Task {
    let [began, changed] = [talk.shown.created_at, talk.shown.updated_at].map(|at| at.to_string());
    Task::new(talk.shown.id, TaskStatus::Working, began, changed).with_poll_interval_ms(LOOKS_EVERY)
}

pub fn begun(talk: &Talk) -> CreateTaskResult {
    CreateTaskResult::new(task(talk).with_status_message("The hub's assistant is working on it"))
}

/// How far it is.
pub async fn look(
    account: &Account,
    talk: &Talk,
    context: &RequestContext<RoleServer>,
    says: impl Fn(String) -> String,
) -> Result<DetailedTask, ErrorData> {
    let task = task(talk);
    let done = |text: String| -> Result<TaskPayload, ErrorData> {
        let result = CallToolResult::success(vec![ContentBlock::text(says(text))]);
        Ok(TaskPayload::Completed { result: object(&result).map_err(failed)? })
    };
    let (task, payload) = match chat::outcome(account, talk.shown.id).await.map_err(failed)? {
        None => (task.with_status_message("The hub's assistant is working on it"), TaskPayload::Working),
        Some(Outcome::Asks(calls)) => match calls.iter().find_map(question).filter(|_| can_ask(context)) {
            Some((key, request)) => {
                let input_requests = [(key, InputRequest::Elicitation(request))].into();
                (task, TaskPayload::InputRequired { input_requests })
            }
            // A yes to something careful only counts from the person, and an app could give it for them.
            None => {
                let asks = calls.iter().find_map(chat::question).unwrap_or_default();
                let message = format!("Waiting for an answer in the Private Home Hub app: {asks}");
                (task.with_status_message(message), TaskPayload::Working)
            }
        },
        Some(Outcome::Failed(problem)) => {
            let result = CallToolResult::error(vec![ContentBlock::text(problem)]);
            (task, TaskPayload::Completed { result: object(&result).map_err(failed)? })
        }
        Some(Outcome::Done(text)) => {
            let last = account.books.last_run(talk.shown.id).await.map_err(failed)?;
            match last {
                Some(RunState::Stopped) => (task, TaskPayload::Cancelled),
                _ => (task, done(text)?),
            }
        }
    };
    Ok(DetailedTask::new(task, payload))
}

fn object(result: &CallToolResult) -> serde_json::Result<JsonObject> {
    serde_json::from_value(serde_json::to_value(result)?)
}

/// What the AI wants to know, with the key that the answer comes back with.
fn question(call: &StoredCall) -> Option<(String, ElicitRequest)> {
    let WaitsFor::Question { question, details, choices } = call.waits_for.as_ref()? else { return None };
    let message = [question.as_str(), details].into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>();
    let mut fields = ElicitationSchema::builder();
    if !choices.is_empty() {
        let choice = EnumSchema::builder(choices.clone()).title("Suggestions").build();
        fields = fields.property(CHOICE, PrimitiveSchemaDefinition::Enum(choice));
    }
    let title = if choices.is_empty() { "Answer" } else { "Something else" };
    let text = PrimitiveSchemaDefinition::String(StringSchema::new().title(title));
    let fields = match choices.is_empty() {
        true => fields.required_property(ANSWER, text),
        false => fields.property(ANSWER, text),
    };
    let params = ElicitRequestParams::FormElicitationParams {
        meta: None,
        message: message.join("\n\n"),
        requested_schema: fields.build().ok()?,
    };
    Some((call.id.to_string(), ElicitRequest::new(params)))
}

/// Hands on what the person has answered. Answers to anything else, or to a question that is over, count for nothing.
pub async fn answer(account: &Arc<Account>, talk: &Talk, answers: InputResponses) -> anyhow::Result<()> {
    let Some(Outcome::Asks(calls)) = chat::outcome(account, talk.shown.id).await? else { return Ok(()) };
    for call in calls.iter().filter(|call| question(call).is_some()) {
        let given = answers.get(&call.id.to_string()).cloned();
        let Some(given) = given.and_then(|given| serde_json::from_value::<ElicitResult>(given).ok()) else { continue };
        let field = |name: &str| {
            let text = given.content.as_ref()?.get(name).and_then(Value::as_str)?.trim();
            (!text.is_empty()).then(|| text.to_owned())
        };
        let answer = match (given.action, field(ANSWER).or_else(|| field(CHOICE))) {
            (ElicitationAction::Accept, Some(text)) => Answer::Text { text },
            // An empty form is no answer yet.
            (ElicitationAction::Accept, None) => continue,
            _ => Answer::Deny { text: String::new() },
        };
        account.books.answer_call(call.id, &serde_json::to_value(answer)?).await?;
        account.nudge(talk.shown.id);
    }
    Ok(())
}
