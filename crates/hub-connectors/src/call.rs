//! Lets a server do something, and waits for what comes of it.
//!
//! A server can stop in the middle to ask the person something. Then the call ends with [`Outcome::Asks`], and goes on with
//! [`go_on`] once there is an answer, hours later if need be. Servers of the newest version and tasks remember where they
//! were, so that works even after the hub was started again. Older ones wait on the open connection.

use std::{sync::Arc, time::Duration};

use data_encoding::BASE64;
use hub_protocol::connectors::Question;
use rmcp::{
    ServiceError,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, CancelTaskParams, ContentBlock, GetTaskParams,
        InputResponses, JsonObject, ReadResourceRequestParams, ReadResourceResponse, ResourceContents, TaskPayload,
        UpdateTaskParams,
    },
};
use serde::{Deserialize, Serialize};
use tokio::{
    sync::mpsc::{self, UnboundedReceiver},
    task::JoinHandle,
};

use crate::{
    ask::{self, Said},
    line::{Asked, Line},
};

/// So often a server may ask or say that it needs more time in one call.
const MOST_ROUNDS: u32 = 25;
const LONGEST_WAIT: Duration = Duration::from_secs(30);

pub enum Outcome {
    Done(Output),
    Asks(Asks),
}

/// What a tool answered.
#[derive(Debug, Default)]
pub struct Output {
    pub text: String,
    pub files: Vec<File>,
    /// The server says that it did not work.
    pub is_failure: bool,
}

#[derive(Debug)]
pub struct File {
    pub kind: String,
    /// The end of its address, if it has one.
    pub name: Option<String>,
    pub bytes: Vec<u8>,
}

pub struct Asks {
    pub questions: Vec<Question>,
    pub then: Then,
}

/// How a call goes on with the answers.
pub enum Then {
    Kept(Kept),
    /// The server waits on its connection.
    Open(Open),
}

/// What it takes to go on later, also after the hub was started again.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "how", rename_all = "snake_case")]
pub enum Kept {
    /// The whole call once more, together with what the server wants to be reminded of.
    Again {
        tool: String,
        input: JsonObject,
        reminder: Option<String>,
        round: u32,
    },
    Task {
        id: String,
    },
}

/// A call that waits for an answer on an open connection.
pub struct Open {
    news: UnboundedReceiver<News>,
    call: Running,
    asked: Vec<(Question, Asked)>,
}

enum News {
    Asked(Asked),
    Done(Result<CallToolResponse, ServiceError>),
}

/// Stops when it is dropped, which also tells the server.
struct Running(JoinHandle<()>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Failed {
    #[error(transparent)]
    Service(#[from] ServiceError),
    /// In words for the AI.
    #[error("{0}")]
    Said(String),
}

type Result<T, E = Failed> = std::result::Result<T, E>;

pub async fn begin(line: &Arc<Line>, tool: &str, input: JsonObject) -> Result<Outcome> {
    call(line, tool.to_owned(), input, None, None, 0).await
}

/// Goes on with what somebody said.
pub async fn go_on(line: &Arc<Line>, questions: &[Question], then: Then, said: &Said) -> Result<Outcome> {
    match then {
        Then::Kept(Kept::Again { tool, input, reminder, round }) => {
            let answers = ask::answers(questions, said);
            call(line, tool, input, Some(answers), reminder, round + 1).await
        }
        Then::Kept(Kept::Task { id }) => {
            line.peer().update_task(UpdateTaskParams::new(id.clone(), ask::answers(questions, said))).await?;
            task(line, id, None).await
        }
        Then::Open(open) => {
            for (question, asked) in open.asked {
                let _ = asked.answer.send(ask::answer(&question, said));
            }
            hear(line, open.news, open.call).await
        }
    }
}

async fn call(
    line: &Arc<Line>,
    tool: String,
    input: JsonObject,
    mut answers: Option<InputResponses>,
    mut reminder: Option<String>,
    from: u32,
) -> Result<Outcome> {
    for round in from..MOST_ROUNDS {
        let mut params = CallToolRequestParams::new(tool.clone()).with_arguments(input.clone());
        params.input_responses = answers.take();
        params.request_state = reminder.take();
        let (tell, news) = mpsc::unbounded_channel();
        let (ask, mut asked) = mpsc::unbounded_channel();
        let running = Running(tokio::spawn({
            let line = line.clone();
            async move {
                let _listening = line.ear().listen(ask);
                let calling = line.peer().call_tool_once(params);
                tokio::pin!(calling);
                loop {
                    tokio::select! {
                        Some(asked) = asked.recv() => { let _ = tell.send(News::Asked(asked)); }
                        done = &mut calling => {
                            let _ = tell.send(News::Done(done));
                            return;
                        }
                    }
                }
            }
        }));
        let more = match hear(line, news, running).await {
            Err(Failed::Service(ServiceError::Cancelled { .. })) => {
                return Err(Failed::Said("The server has stopped this".into()));
            }
            Ok(Outcome::Asks(Asks { questions, then: Then::Kept(Kept::Again { reminder, .. }) })) => {
                (questions, reminder)
            }
            other => return other,
        };
        let (questions, next) = more;
        if !questions.is_empty() {
            let then = Then::Kept(Kept::Again { tool, input, reminder: next, round });
            return Ok(Outcome::Asks(Asks { questions, then }));
        }
        // It only wants to be asked again a little later.
        reminder = next;
        tokio::time::sleep(Duration::from_secs(1 << round.min(4))).await;
    }
    Err(Failed::Said("The server keeps asking and does not finish".into()))
}

/// Waits for what happens next in a call.
async fn hear(line: &Arc<Line>, mut news: UnboundedReceiver<News>, call: Running) -> Result<Outcome> {
    loop {
        match news.recv().await {
            Some(News::Asked(asked)) => match ask::question("question", &asked.question) {
                Ok(question) => {
                    let asked = vec![(question.clone(), asked)];
                    let then = Then::Open(Open { news, call, asked });
                    return Ok(Outcome::Asks(Asks { questions: vec![question], then }));
                }
                // Dropping it says to the server that nobody answers.
                Err(why) => tracing::info!("A question of a server was left out: {why}"),
            },
            Some(News::Done(done)) => return answered(line, done?).await,
            None => return Err(Failed::Said("The connection to the server has ended".into())),
        }
    }
}

async fn answered(line: &Arc<Line>, response: CallToolResponse) -> Result<Outcome> {
    match response {
        CallToolResponse::Complete(result) => Ok(Outcome::Done(output(result))),
        CallToolResponse::InputRequired(more) => {
            let questions = ask::questions(&more.input_requests.unwrap_or_default()).map_err(Failed::Said)?;
            // Whoever asked knows the rest.
            let (tool, input, round) = Default::default();
            let then = Then::Kept(Kept::Again { tool, input, reminder: more.request_state, round });
            Ok(Outcome::Asks(Asks { questions, then }))
        }
        CallToolResponse::Task(created) => task(line, created.task.task_id, created.task.poll_interval_ms).await,
        _ => Err(Failed::Said("The server answered in a way that the hub does not know".into())),
    }
}

/// Tells the server that nobody needs a task any more, unless it has ended.
struct Wanted {
    line: Arc<Line>,
    task: Option<String>,
}

impl Drop for Wanted {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            let line = self.line.clone();
            tokio::spawn(async move { line.peer().cancel_task(CancelTaskParams::new(task)).await });
        }
    }
}

/// Asks after something that takes longer until it is done.
async fn task(line: &Arc<Line>, id: String, pace: Option<u64>) -> Result<Outcome> {
    let mut wanted = Wanted { line: line.clone(), task: Some(id.clone()) };
    let mut pace = Duration::from_millis(pace.unwrap_or(1_000));
    loop {
        tokio::time::sleep(pace.clamp(Duration::from_millis(200), LONGEST_WAIT)).await;
        let now = line.peer().get_task(GetTaskParams::new(id.clone())).await?.task;
        // Without a wish of the server, there is less and less hurry.
        pace = now.task.poll_interval_ms.map_or(pace * 3 / 2, Duration::from_millis);
        match now.payload {
            TaskPayload::Working => {}
            TaskPayload::InputRequired { input_requests } => {
                let questions = ask::questions(&input_requests).map_err(Failed::Said)?;
                wanted.task = None;
                return Ok(Outcome::Asks(Asks { questions, then: Then::Kept(Kept::Task { id }) }));
            }
            TaskPayload::Completed { result } => {
                wanted.task = None;
                let result = serde_json::from_value(result.into());
                let result = result.map_err(|_| Failed::Said("The result of the server can't be read".into()))?;
                return Ok(Outcome::Done(output(result)));
            }
            TaskPayload::Failed { error } => {
                wanted.task = None;
                let why = error.get("message").and_then(|why| why.as_str()).unwrap_or("no reason given");
                return Err(Failed::Said(format!("The server could not do it: {why}")));
            }
            _ => {
                wanted.task = None;
                return Err(Failed::Said("The server has stopped this".into()));
            }
        }
    }
}

fn output(result: CallToolResult) -> Output {
    let mut output = Output { is_failure: result.is_error == Some(true), ..Output::default() };
    let mut texts = Vec::new();
    for block in result.content {
        match block {
            ContentBlock::Text(text) => texts.push(text.text),
            ContentBlock::Image(image) => output.files.extend(file(&image.mime_type, None, &image.data)),
            ContentBlock::Audio(audio) => output.files.extend(file(&audio.mime_type, None, &audio.data)),
            ContentBlock::Resource(resource) => contents(resource.resource, &mut texts, &mut output.files),
            ContentBlock::ResourceLink(link) => {
                let name = link.title.unwrap_or(link.name);
                let about = link.description.map(|about| format!(": {about}")).unwrap_or_default();
                texts.push(format!("[{name}]({}){about}", link.uri));
            }
            _ => texts.push("[something that the hub does not know]".into()),
        }
    }
    // A server that has structured data writes the same as text, unless it is sloppy.
    if texts.is_empty()
        && let Some(data) = result.structured_content
    {
        texts.push(serde_json::to_string_pretty(&data).unwrap_or_default());
    }
    output.text = texts.join("\n\n");
    output
}

fn contents(resource: ResourceContents, texts: &mut Vec<String>, files: &mut Vec<File>) {
    match resource {
        ResourceContents::TextResourceContents { uri, text, .. } => texts.push(format!("{uri}\n\n{text}")),
        ResourceContents::BlobResourceContents { uri, mime_type, blob, .. } => {
            let kind = mime_type.as_deref().unwrap_or("application/octet-stream");
            files.extend(file(kind, uri.rsplit('/').next(), &blob));
        }
        _ => {}
    }
}

fn file(kind: &str, name: Option<&str>, data: &str) -> Option<File> {
    let bytes = BASE64.decode(data.as_bytes()).ok()?;
    let name = name.filter(|name| !name.is_empty()).map(str::to_owned);
    Some(File { kind: kind.to_owned(), name, bytes })
}

/// Something that a server has to read, such as a file or a page.
pub async fn read(line: &Arc<Line>, address: &str) -> Result<Output> {
    let params = ReadResourceRequestParams::new(address.to_owned());
    let result = match line.peer().read_resource_once(params).await? {
        ReadResourceResponse::Complete(result) => result,
        _ => return Err(Failed::Said("The server asks for something first, which only works with its tools".into())),
    };
    let (mut texts, mut files) = (Vec::new(), Vec::new());
    result.contents.into_iter().for_each(|one| contents(one, &mut texts, &mut files));
    Ok(Output { text: texts.join("\n\n"), files, is_failure: false })
}
