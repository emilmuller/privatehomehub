//! The hub for other AI apps, over the Model Context Protocol. People who like another assistant better can give it
//! what their home knows, and it can hand work to the hub's own AI.
//!
//! An app gets a few of the tools the hub's AI has. It cannot do more than its person allowed: without access to
//! private things, the private database does not exist for it.

mod tasks;

use std::{sync::Arc, time::Duration};

use axum::{
    body::Body,
    extract::{Request, State},
    response::Response,
};
use hub_connectors::words;
use hub_home::Entry;
use hub_protocol::ai::{Content, Conversation, ConversationKind, ConversationState};
use hub_web::{ApiError, AppUser, Area, OutsideApp};
use jiff::Timestamp;
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, CancelTaskParams, ContentBlock, GetTaskParams,
        GetTaskResult, Implementation, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
        Tool as McpTool, ToolAnnotations, UpdateTaskParams,
    },
    service::RequestContext,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::never::NeverSessionManager,
    },
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    Agents,
    account::Account,
    books::{Books, NewLetter, Origin, Talk},
    chat, hidden,
    secrecy::Secrecy,
    tools::{self, Failure, Place, USE_DEVICES, Work},
};

pub const PATH: &str = "/mcp";

pub const AREA: Area = Area {
    id: "ai",
    name: "AI and data",
    about: "View and change the data in your home, and give tasks to your hub's AI",
    can_write: true,
    path: Some(PATH),
};

/// Those that work without one of the hub's own conversations, and whether they need access to private things.
const OFFERED: [(&str, bool); 11] = [
    ("search", false),
    ("describe_data", false),
    ("query", false),
    ("change_data", false),
    ("agenda", false),
    ("save_event", false),
    ("delete_event", false),
    (tools::OPEN, true),
    ("remember", true),
    ("notify", true),
    (USE_DEVICES, false),
];

const ASK: &str = "ask_hub_ai";

/// Apps give up on calls that take much longer.
const PATIENCE: Duration = Duration::from_secs(4 * 60);

const ABOUT: &str = "\
This is a private home hub: a computer in someone's home that keeps the family's calendar, people, photos, files, \
lists and whatever else matters to them, in PostgreSQL.

The database “home” is shared: everyone in the household sees what is in it. Every thing is a row in the table \
entities, whatever its kind, and links connects any two of them. Kinds with details of their own have a table whose id \
refers to entities. Call describe_data once before you write SQL, so that you know the tables. When you create a table, \
describe it with COMMENT ON.";

const WITH_PRIVATE: &str = "\
The database “private” belongs only to the person you work for. What they share with only some of the people at home, such \
as “Anna” or “Anna, Ben”, is in a database with that name. Do not put anything from these into home unless they \
want that. search and open show what the hub's own AI has learned about them.";

const WITHOUT_PRIVATE: &str = "You have no access to private things, so always use the database “home”.";

const WITH_ASK: &str = "\
ask_hub_ai hands a task to the hub's own AI. It knows this home, can plan reminders and regular work, watch things and \
build new lists and tables, and goes on working after you are done. Use it for anything that should happen later.";

#[derive(Deserialize, JsonSchema)]
struct AskInput {
    /// What it should do or answer, with everything it needs to know. Leave it out to wait longer for an answer.
    #[serde(default)]
    task: Option<String>,
    /// From an earlier answer, to go on in the same conversation.
    #[serde(default)]
    conversation: Option<Uuid>,
}

/// One request of an app, on behalf of one person.
#[derive(Clone)]
struct Server {
    account: Arc<Account>,
    app: String,
    user: AppUser,
    can_write: bool,
}

pub async fn answer(State(agents): State<Agents>, app: OutsideApp, request: Request) -> Result<Response, ApiError> {
    let user = app.may(AREA.read())?;
    let can_write = app.may(AREA.write()).is_ok();
    let account = agents.account(user.user_id, user.person_id).await?;
    let server = Server { account, app: app.name().into(), user, can_write };
    let config = StreamableHttpServerConfig::default()
        // Every request says who it is from, so there is nothing to remember in between.
        .with_legacy_session_mode(false)
        // The door for other apps has checked where the request comes from.
        .disable_allowed_hosts()
        .disable_allowed_origins();
    let service =
        StreamableHttpService::new(move || Ok(server.clone()), Arc::new(NeverSessionManager::default()), config);
    Ok(service.handle(request).await.map(Body::new))
}

impl Server {
    fn is_offered(&self, name: &str) -> bool {
        if name == ASK {
            // It can reach private things and change what it likes, so an app needs both to use it.
            return self.user.private && self.can_write;
        }
        if name == USE_DEVICES && self.account.hub.plugins.is_empty() {
            return false;
        }
        let Some((_, is_private)) = OFFERED.iter().find(|(offered, _)| *offered == name) else { return false };
        let changes = tools::own(name).is_none_or(|tool| tool.changes()) || name == "remember";
        (self.user.private || !is_private) && (self.can_write || !changes)
    }

    fn tools(&self) -> Vec<McpTool> {
        let offered = OFFERED.iter().filter(|(name, _)| self.is_offered(name));
        let places = tools::places(&self.account, &self.work().talk);
        let mut all: Vec<_> = offered
            .filter_map(|(name, _)| tools::own(name))
            .map(|tool| {
                let mut definition = tool.definition();
                if tool.name() == tools::OPEN {
                    definition.description.push_str(&places);
                }
                described(tool.name(), definition.description, definition.input, tool.changes())
            })
            .collect();
        if self.is_offered(ASK) {
            let about = "Gives a task to the hub's own AI and waits for its answer. It can take a few minutes. If it \
                         needs longer, it goes on, and you can look again with the id of the conversation.";
            let input = schemars::generate::SchemaSettings::draft2020_12().with(|s| s.inline_subschemas = true);
            let input = input.into_generator().into_root_schema_for::<AskInput>().to_value();
            all.push(described(ASK, about.into(), input, true));
        }
        all
    }

    async fn call(&self, name: &str, input: Value) -> Result<Vec<ContentBlock>, Failure> {
        if !self.is_offered(name) {
            return Err(Failure(format!("There is no tool called {name}, or this app may not use it")));
        }
        if name == ASK {
            let output = self.ask(serde_json::from_value(input)?).await?;
            self.note(vec![], None, "Answers of the assistant").await;
            return Ok(vec![ContentBlock::text(output)]);
        }
        let is_open =
            |database: &Value| database.as_str().is_none_or(|name| Place::from(name.to_owned()) == Place::Home);
        if !self.user.private && !is_open(&input["database"]) {
            return Err(Failure("This app has no access to private things. Use the database home.".into()));
        }
        let tool = tools::own(name).ok_or_else(|| Failure(format!("There is no tool called {name}")))?;
        let work = self.work();
        if name == USE_DEVICES && tool.permission(&work, &input).await?.is_some() {
            return Err(Failure("This needs the person's approval, which only works in the hub's own app".into()));
        }
        let output = tools::CALL.scope(String::new(), work.doer.does(tool.run(&work, &input))).await;
        if tool.changes() {
            self.account.show_changes();
        }
        let output = output?;
        if !output.secrecy.is_open() && !self.user.private {
            return Err(Failure("This app has no access to private things.".into()));
        }
        let title = hidden::text(&tool.title(&input));
        let deeds = if tool.changes() { vec![work.doer.deed] } else { vec![] };
        self.note(deeds, Some(title.clone()).filter(|_| !tool.changes()), &title).await;
        let pictures = work.extras_of("").pictures.into_iter();
        let pictures = pictures.map(|picture| ContentBlock::image(picture.data, picture.media_type));
        Ok(std::iter::once(ContentBlock::text(output.text)).chain(pictures).collect())
    }

    /// Lets the person read in Activity what the app looked at and changed. All of that has left the home with it.
    async fn note(&self, deeds: Vec<Uuid>, source: Option<String>, what: &str) {
        let entry = Entry::hub(format!("app:{}", self.user.app_id), format!("{} used the hub", self.app))
            .because("You connected this app")
            .sent(&self.app, what);
        self.account.note(Entry { deeds, sources: source.into_iter().collect(), ..entry }).await;
    }

    /// The tools expect a conversation. This one is not written down anywhere, because it happens in the other app.
    fn work(&self) -> Work {
        let now = Timestamp::now();
        let shown = Conversation {
            id: Uuid::nil(),
            title: String::new(),
            kind: ConversationKind::Chat,
            parent: None,
            state: ConversationState::Working,
            problem: None,
            asks: None,
            model: None,
            effort: None,
            project: None,
            computer: None,
            also_on: Vec::new(),
            calls: vec![],
            task: None,
            archived: false,
            created_at: now,
            updated_at: now,
        };
        // Whatever the app writes down may repeat something private it has seen.
        let mut work = Work::new(
            self.account.clone(),
            Talk {
                source: None,
                from_outside: false,
                shown,
                head: None,
                secrecy: Secrecy::Own,
                asks_first: false,
                for_task: None,
                about: vec![],
                used: vec![],
                is_in_a_folder: false,
                has_choice: false,
                written_on: None,
            },
            Origin::Person,
        );
        work.is_outside = !self.user.private;
        work
    }

    /// Gives the task to the AI, and returns the conversation about it.
    async fn hand_over(&self, input: AskInput) -> Result<Talk, Failure> {
        let books = &self.account.books;
        let talk = match input.conversation {
            Some(id) => books.talk(id).await?.ok_or_else(|| Failure("There is no such conversation".into()))?,
            None => books.new_talk(ConversationKind::Chat, "", None, None, &Secrecy::Open).await?,
        };
        match input.task.filter(|task| !task.trim().is_empty()) {
            Some(task) => {
                let content = vec![Content::Text { text: task }];
                let letter =
                    NewLetter { notice: false, content, ..NewLetter::notice(Origin::Person, String::new(), false) };
                Books::post(&mut *books.pool.acquire().await?, talk.shown.id, &letter).await?;
                self.account.nudge(talk.shown.id);
            }
            None if input.conversation.is_none() => return Err(Failure("Say what it should do".into())),
            None => {}
        }
        Ok(talk)
    }

    /// The conversation behind a task, for an app that may hand over work.
    async fn task(&self, id: &str) -> Result<Talk, ErrorData> {
        if !self.is_offered(ASK) {
            return Err(ErrorData::invalid_params("This app may not hand over work", None));
        }
        tasks::find(&self.account, id).await
    }

    async fn ask(&self, input: AskInput) -> Result<String, Failure> {
        let id = self.hand_over(input).await?.shown.id;
        let answer = tokio::time::timeout(PATIENCE, chat::finished(&self.account, id)).await;
        let look = |text: String| with_conversation(text, id);
        Ok(match answer {
            Err(_) => look("It is still working on it. Call this again with only the conversation to wait on.".into()),
            Ok(Err(error)) => return Err(Failure(format!("{error}"))),
            Ok(Ok(chat::Outcome::Failed(problem))) => return Err(Failure(problem)),
            Ok(Ok(chat::Outcome::Asks(calls))) => look(format!(
                "It needs something from the person first, who can answer in the hub's app, in this conversation: {}",
                calls.iter().find_map(chat::question).unwrap_or_default()
            )),
            Ok(Ok(chat::Outcome::Done(text))) => look(text),
        })
    }
}

fn with_conversation(text: String, id: Uuid) -> String {
    format!("{text}\n\n[conversation {id}]")
}

fn described(name: &'static str, about: String, input: Value, changes: bool) -> McpTool {
    let input = match input {
        Value::Object(input) => input,
        _ => Default::default(),
    };
    let title = if name == ASK { "Ask the hub's assistant".into() } else { words(name) };
    let mut hints = ToolAnnotations::with_title(title.clone());
    hints.read_only_hint = Some(!changes);
    // Everything else only adds something.
    hints.destructive_hint = Some(["change_data", "delete_event", "save_event", USE_DEVICES, ASK].contains(&name));
    hints.open_world_hint = Some(false);
    let mut tool = McpTool::new(name, about, input).with_annotations(hints);
    tool.title = Some(title);
    tool
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        let mut about = vec![ABOUT, if self.user.private { WITH_PRIVATE } else { WITHOUT_PRIVATE }];
        if self.is_offered(ASK) {
            about.push(WITH_ASK);
        }
        let mut name = Implementation::new("private-home-hub", env!("CARGO_PKG_VERSION"));
        name.title = Some("Private Home Hub".into());
        let mut can = ServerCapabilities::builder().enable_tools().build();
        if self.is_offered(ASK) {
            can.extensions = ServerCapabilities::builder().enable_tasks().build().extensions;
        }
        let mut info = ServerConfig::new(can);
        info.server_info = name;
        info.with_instructions(about.join("\n\n"))
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(self.tools()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let input = request.arguments.map_or_else(|| json!({}), Value::Object);
        if request.name == ASK && self.is_offered(ASK) && tasks::knows_tasks(&context) {
            let begun = match serde_json::from_value(input) {
                Ok(input) => self.hand_over(input).await,
                Err(error) => Err(error.into()),
            };
            return Ok(match begun {
                Ok(talk) => tasks::begun(&talk).into(),
                Err(failure) => CallToolResult::error(vec![ContentBlock::text(failure.0)]).into(),
            });
        }
        Ok(match self.call(&request.name, input).await {
            Ok(content) => CallToolResult::success(content),
            Err(failure) => CallToolResult::error(vec![ContentBlock::text(failure.0)]),
        }
        .into())
    }

    async fn get_task(
        &self,
        request: GetTaskParams,
        context: RequestContext<RoleServer>,
    ) -> Result<GetTaskResult, ErrorData> {
        let talk = self.task(&request.task_id).await?;
        let id = talk.shown.id;
        let task = tasks::look(&self.account, &talk, &context, |text| with_conversation(text, id)).await?;
        if task.status().is_terminal() {
            self.note(vec![], None, "Answers of the assistant").await;
        }
        Ok(GetTaskResult::new(task))
    }

    async fn update_task(&self, request: UpdateTaskParams, _: RequestContext<RoleServer>) -> Result<(), ErrorData> {
        let talk = self.task(&request.task_id).await?;
        tasks::answer(&self.account, &talk, request.input_responses).await.map_err(tasks::failed)
    }

    async fn cancel_task(&self, request: CancelTaskParams, _: RequestContext<RoleServer>) -> Result<(), ErrorData> {
        let talk = self.task(&request.task_id).await?;
        self.account.books.ask_to_stop(talk.shown.id).await.map_err(tasks::failed)?;
        self.account.nudge(talk.shown.id);
        Ok(())
    }
}
