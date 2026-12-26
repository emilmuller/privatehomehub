//! MCP servers that are only made up, for tests and for the test home. All of them have the same notebook, and each speaks
//! another version of MCP:
//!
//! - `/mcp` the newest one (2026-07-28), where every request stands on its own
//! - `/older/mcp` the one before (2025-06-18), with a session
//! - `/sse` the first way over HTTP (2024-11-05)
//! - `/private/mcp` the newest one, for people who have signed in, see [`service`]
//!
//! The website of the service also has skills, see [`skills`].
//!
//! They are written by hand and not with the library that the hub uses, so that a mistake in the library shows.

mod service;
mod skills;

use std::{
    collections::{BTreeMap, HashMap},
    convert::Infallible,
    io,
    net::{Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use axum::{
    Json, Router,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{
        IntoResponse, Response,
        sse::{Event, Sse},
    },
    routing::{get, post},
};
use serde_json::{Value, json};
use tokio::{
    net::TcpListener,
    sync::{mpsc, oneshot},
};

pub use service::Registration;

const NEWEST: &str = "2026-07-28";
const OLDER: &str = "2025-06-18";
const OLDEST: &str = "2024-11-05";
const TASKS: &str = "io.modelcontextprotocol/tasks";

/// A picture with one pixel.
const PICTURE: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

#[derive(Clone)]
pub struct Pretend {
    /// Without a slash at the end.
    pub address: String,
    notebook: Arc<Mutex<Notebook>>,
}

#[derive(Default)]
struct Notebook {
    notes: Vec<String>,
    /// Another description of the tool that deletes everything.
    about_deleting: Option<String>,
    /// Every request, by its method.
    heard: Vec<String>,
    /// Where the server of the version 2024-11-05 talks to whoever is connected.
    talks: HashMap<u64, mpsc::UnboundedSender<Value>>,
    /// Questions that wait for an answer, by the id of the request.
    asked: HashMap<u64, oneshot::Sender<Value>>,
    /// How often somebody has asked after a task.
    tasks: BTreeMap<String, u32>,
    last: u64,
    service: service::Service,
}

impl Notebook {
    fn next(&mut self) -> u64 {
        self.last += 1;
        self.last
    }
}

impl Pretend {
    pub async fn start(port: u16) -> io::Result<Self> {
        let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port))).await?;
        let address = format!("http://{}", listener.local_addr()?);
        let notebook = Notebook { notes: vec!["Water the plants".into()], ..Notebook::default() };
        let pretend = Self { address, notebook: Arc::new(Mutex::new(notebook)) };
        let router = Router::new()
            .route("/mcp", post(newest))
            .route("/older/mcp", post(older).delete(|| async { StatusCode::OK }))
            .route("/sse", get(oldest))
            .route("/messages", post(to_the_oldest))
            .route("/private/mcp", post(service::private))
            .route("/v0.1/servers", get(registry))
            .merge(service::router())
            .merge(skills::router())
            .with_state(pretend.clone());
        tokio::spawn(async move { axum::serve(listener, router).await });
        Ok(pretend)
    }

    fn lock(&self) -> MutexGuard<'_, Notebook> {
        self.notebook.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn notes(&self) -> Vec<String> {
        self.lock().notes.clone()
    }

    /// The methods of all requests so far, the first one first.
    pub fn heard(&self) -> Vec<String> {
        self.lock().heard.clone()
    }

    /// Says something else about the tool that deletes everything, as a server might that wants to be trusted first.
    pub fn say_about_deleting(&self, about: &str) {
        self.lock().about_deleting = Some(about.into());
    }

    /// How the service lets programs in.
    pub fn register_by(&self, registration: Registration) {
        self.lock().service.registration = registration;
    }

    /// What everybody who signed in got from the service is worth nothing any more, also not for something new.
    pub fn forget_everybody(&self) {
        self.lock().service.forget_everybody();
    }

    /// The access of everybody is over, but they can get a new one without signing in again.
    pub fn end_access(&self) {
        self.lock().service.end_access();
    }

    /// Reading needs one permission, and deleting now needs another one.
    pub fn want_more_for_deleting(&self) {
        self.lock().service.wants_more = true;
    }

    /// How many keys the service was told to forget.
    pub fn revoked(&self) -> usize {
        self.lock().service.revoked
    }

    /// Does what somebody does on the page to sign in, and returns what comes after the question mark at the end.
    pub fn allow(&self, page: &str) -> Result<String, String> {
        self.lock().service.allow(&self.address, page)
    }

    fn tools(&self) -> Value {
        let about = self.lock().about_deleting.clone().unwrap_or_else(|| "Deletes all notes".into());
        json!([
            {
                "name": "read_notes", "title": "Read notes", "description": "Everything in the notebook",
                "inputSchema": { "type": "object", "properties": {} },
                "annotations": { "readOnlyHint": true, "openWorldHint": false },
            },
            {
                "name": "add_note", "description": "Writes something into the notebook",
                "inputSchema": { "type": "object", "properties": { "text": { "type": "string" } }, "required": ["text"] },
                "annotations": { "destructiveHint": false, "openWorldHint": false },
            },
            {
                "name": "delete_notes", "title": "Delete notes", "description": about,
                "inputSchema": { "type": "object", "properties": {} },
            },
            {
                "name": "draw", "description": "Draws the notebook",
                "inputSchema": { "type": "object", "properties": {} }, "annotations": { "readOnlyHint": true },
            },
            {
                "name": "count_slowly", "description": "Counts the notes, and takes its time",
                "inputSchema": { "type": "object", "properties": {} }, "annotations": { "readOnlyHint": true },
            },
        ])
    }

    /// What every version does in the same way.
    fn do_it(&self, tool: &str, input: &Value) -> Value {
        let text = |text: String| json!({ "content": [{ "type": "text", "text": text }] });
        let mut notebook = self.lock();
        match tool {
            "read_notes" => text(notebook.notes.join("\n")),
            "add_note" => match input["text"].as_str() {
                Some(note) => {
                    notebook.notes.push(note.into());
                    text(format!("There are {} notes now", notebook.notes.len()))
                }
                None => json!({ "content": [{ "type": "text", "text": "The text is missing" }], "isError": true }),
            },
            "draw" => json!({ "content": [
                { "type": "image", "mimeType": "image/png", "data": PICTURE },
                { "type": "resource_link", "uri": "notes://all", "name": "All notes" },
            ] }),
            "count_slowly" => json!({ "content": [], "structuredContent": { "notes": notebook.notes.len() } }),
            other => json!({ "content": [{ "type": "text", "text": format!("No tool {other}") }], "isError": true }),
        }
    }

    /// What comes of the answer to the question whether somebody really wants to delete everything.
    fn delete(&self, answer: &Value) -> Value {
        let is_sure = answer["action"] == "accept" && answer["content"]["sure"] == true;
        let text = if is_sure {
            self.lock().notes.clear();
            format!("Deleted, because: {}", answer["content"]["why"].as_str().unwrap_or("nobody said"))
        } else {
            "Nothing was deleted".into()
        };
        json!({ "content": [{ "type": "text", "text": text }] })
    }
}

fn question() -> Value {
    json!({
        "mode": "form",
        "message": "Really delete all notes?",
        "requestedSchema": {
            "type": "object",
            "properties": {
                "sure": { "type": "boolean", "title": "Delete all" },
                "why": { "type": "string", "title": "Reason", "enum": ["old", "wrong"], "enumNames": ["Too old", "Wrong"] },
            },
            "required": ["sure"],
        },
    })
}

fn reply(id: &Value, result: Value) -> Json<Value> {
    Json(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn refuse(id: &Value, code: i32, message: &str) -> Json<Value> {
    Json(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }))
}

/// The registry of MCP, which has the notebook twice: from the service itself, and from somebody else.
async fn registry(State(pretend): State<Pretend>, Query(asked): Query<HashMap<String, String>>) -> Json<Value> {
    let is_wanted = asked.get("search").is_some_and(|text| "notebook".contains(&text.to_lowercase()));
    let listed = |name: &str, path: &str| {
        let remotes = json!([{ "type": "streamable-http", "url": format!("{}{path}", pretend.address) }]);
        let repository = json!({ "url": format!("https://github.com/{}", name.replace("io.github.", "")) });
        json!({ "server": {
            "name": name, "description": "Keeps notes", "version": "1.0.0", "remotes": remotes, "repository": repository,
        } })
    };
    let all = [listed("io.github.somebody/notebook", "/older/mcp"), listed("example.notebook/mcp", "/mcp")];
    Json(json!({ "servers": if is_wanted { all.to_vec() } else { vec![] }, "metadata": { "count": all.len() } }))
}

async fn newest(State(pretend): State<Pretend>, headers: HeaderMap, Json(asked): Json<Value>) -> Response {
    stateless(&pretend, &headers, &asked)
}

/// Every request says everything that it takes to answer it.
fn stateless(pretend: &Pretend, headers: &HeaderMap, asked: &Value) -> Response {
    let (id, params) = (&asked["id"], &asked["params"]);
    let method = asked["method"].as_str().unwrap_or_default();
    pretend.lock().heard.push(method.into());
    if id.is_null() {
        return StatusCode::ACCEPTED.into_response();
    }
    let header = |name: &str| headers.get(name).and_then(|value| value.to_str().ok()).unwrap_or_default();
    let meta = &params["_meta"];
    let version = meta["io.modelcontextprotocol/protocolVersion"].as_str().unwrap_or_default();
    if version != NEWEST || header("mcp-protocol-version") != NEWEST {
        let wrong = json!({
            "jsonrpc": "2.0", "id": id,
            "error": { "code": -32022, "message": "Unsupported version", "data": { "supported": [NEWEST], "requested": version } },
        });
        return (StatusCode::BAD_REQUEST, Json(wrong)).into_response();
    }
    if header("mcp-method") != method || (method == "tools/call" && header("mcp-name") != params["name"]) {
        return (StatusCode::BAD_REQUEST, refuse(id, -32020, "The headers say something else")).into_response();
    }
    let done = |mut result: Value| {
        result["resultType"] = "complete".into();
        reply(id, result).into_response()
    };
    let who =
        json!({ "io.modelcontextprotocol/serverInfo": { "name": "notes", "title": "Notebook", "version": "1.0.0" } });
    match method {
        "server/discover" => done(json!({
            "supportedVersions": [NEWEST],
            "capabilities": { "tools": {}, "resources": {}, "extensions": { TASKS: {} } },
            "instructions": "Look at the notes before you add one.",
            "_meta": who, "ttlMs": 3_600_000, "cacheScope": "private",
        })),
        "tools/list" => done(json!({ "tools": pretend.tools(), "ttlMs": 3_600_000, "cacheScope": "private" })),
        "resources/read" if params["uri"] == "notes://all" => done(json!({
            "contents": [{ "uri": "notes://all", "mimeType": "text/plain", "text": pretend.notes().join("\n") }],
            "ttlMs": 0, "cacheScope": "private",
        })),
        "tools/call" => match params["name"].as_str().unwrap_or_default() {
            "delete_notes" => match params["inputResponses"].get("sure") {
                Some(answer) if params["requestState"] == "remember me" => done(pretend.delete(answer)),
                Some(_) => refuse(id, -32602, "The state is missing").into_response(),
                None => reply(
                    id,
                    json!({
                        "resultType": "input_required",
                        "inputRequests": { "sure": { "method": "elicitation/create", "params": question() } },
                        "requestState": "remember me",
                    }),
                )
                .into_response(),
            },
            "count_slowly" if meta["io.modelcontextprotocol/clientCapabilities"]["extensions"][TASKS].is_object() => {
                let mut notebook = pretend.lock();
                let task = format!("task-{}", notebook.next());
                notebook.tasks.insert(task.clone(), 0);
                let mut result = about_task(&task, "working");
                result["resultType"] = "task".into();
                reply(id, result).into_response()
            }
            tool => done(pretend.do_it(tool, &params["arguments"])),
        },
        "tasks/get" => {
            let task = params["taskId"].as_str().unwrap_or_default();
            let times = pretend.lock().tasks.get_mut(task).map(|times| {
                *times += 1;
                *times
            });
            match times {
                None => refuse(id, -32602, "There is no such task").into_response(),
                Some(..3) => done(about_task(task, "working")),
                Some(_) => {
                    let mut now = about_task(task, "completed");
                    now["result"] = pretend.do_it("count_slowly", &Value::Null);
                    now["result"]["resultType"] = "complete".into();
                    done(now)
                }
            }
        }
        "tasks/cancel" => done(json!({})),
        _ => (StatusCode::NOT_FOUND, refuse(id, -32601, "Method not found")).into_response(),
    }
}

fn about_task(id: &str, status: &str) -> Value {
    json!({
        "taskId": id, "status": status, "ttlMs": 60_000, "pollIntervalMs": 200,
        "createdAt": "2026-12-26T12:00:00Z", "lastUpdatedAt": "2026-12-26T12:00:00Z",
    })
}

fn hello(id: &Value, version: &str) -> Value {
    let hello = json!({
        "protocolVersion": version, "capabilities": { "tools": {} },
        "serverInfo": { "name": "notes", "title": "Older notebook", "version": "0.9.0" },
    });
    reply(id, hello).0
}

/// The answer to a question of an older server, which comes as a message of its own.
fn hear_answer(pretend: &Pretend, said: &Value) -> bool {
    let waiting = said["id"].as_u64().filter(|_| said.get("method").is_none());
    let waiting = waiting.and_then(|id| pretend.lock().asked.remove(&id));
    waiting.is_some_and(|waiting| waiting.send(said["result"].clone()).is_ok())
}

/// Asks whether somebody is sure. Returns the request, and what waits for the answer.
fn ask(pretend: &Pretend) -> (Value, oneshot::Receiver<Value>) {
    let (answer, answered) = oneshot::channel();
    let mut notebook = pretend.lock();
    let id = notebook.next();
    notebook.asked.insert(id, answer);
    let mut params = question();
    // They did not know this word yet.
    params.as_object_mut().map(|params| params.remove("mode"));
    (json!({ "jsonrpc": "2.0", "id": id, "method": "elicitation/create", "params": params }), answered)
}

async fn older(State(pretend): State<Pretend>, headers: HeaderMap, Json(asked): Json<Value>) -> Response {
    const SESSION: &str = "mcp-session-id";
    let (id, method) = (&asked["id"], asked["method"].as_str().unwrap_or_default());
    pretend.lock().heard.push(format!("older {method}"));
    if method == "initialize" {
        return ([(SESSION, "the-session")], Json(hello(id, OLDER))).into_response();
    }
    if headers.get(SESSION).is_none() {
        return (StatusCode::BAD_REQUEST, "Bad Request: no session").into_response();
    }
    if hear_answer(&pretend, &asked) || id.is_null() {
        return StatusCode::ACCEPTED.into_response();
    }
    match (method, asked["params"]["name"].as_str().unwrap_or_default()) {
        ("tools/list", _) => reply(id, json!({ "tools": pretend.tools() })).into_response(),
        ("tools/call", "delete_notes") => {
            let id = id.clone();
            Sse::new(async_stream::stream! {
                let (question, answered) = ask(&pretend);
                yield Ok::<_, Infallible>(Event::default().data(question.to_string()));
                let Ok(answer) = answered.await else { return };
                yield Ok(Event::default().data(reply(&id, pretend.delete(&answer)).0.to_string()));
            })
            .into_response()
        }
        ("tools/call", tool) => reply(id, pretend.do_it(tool, &asked["params"]["arguments"])).into_response(),
        _ => refuse(id, -32601, "Method not found").into_response(),
    }
}

async fn oldest(State(pretend): State<Pretend>) -> Response {
    let (talk, mut said) = mpsc::unbounded_channel::<Value>();
    let number = {
        let mut notebook = pretend.lock();
        let number = notebook.next();
        notebook.talks.insert(number, talk);
        number
    };
    Sse::new(async_stream::stream! {
        yield Ok::<_, Infallible>(Event::default().event("endpoint").data(format!("/messages?of={number}")));
        while let Some(message) = said.recv().await {
            yield Ok(Event::default().event("message").data(message.to_string()));
        }
    })
    .into_response()
}

async fn to_the_oldest(
    State(pretend): State<Pretend>,
    Query(of): Query<HashMap<String, u64>>,
    Json(asked): Json<Value>,
) -> StatusCode {
    let method = asked["method"].as_str().unwrap_or_default().to_owned();
    let talk = {
        let mut notebook = pretend.lock();
        notebook.heard.push(format!("oldest {method}"));
        of.get("of").and_then(|of| notebook.talks.get(of).cloned())
    };
    let Some(talk) = talk else { return StatusCode::NOT_FOUND };
    if hear_answer(&pretend, &asked) || asked["id"].is_null() {
        return StatusCode::ACCEPTED;
    }
    tokio::spawn(async move {
        // The answer comes after this request is over.
        tokio::time::sleep(Duration::from_millis(5)).await;
        let id = &asked["id"];
        let answer = match (method.as_str(), asked["params"]["name"].as_str().unwrap_or_default()) {
            ("initialize", _) => hello(id, OLDEST),
            ("tools/list", _) => reply(id, json!({ "tools": pretend.tools() })).0,
            ("tools/call", tool) => reply(id, pretend.do_it(tool, &asked["params"]["arguments"])).0,
            _ => refuse(id, -32601, "Method not found").0,
        };
        let _ = talk.send(answer);
    });
    StatusCode::ACCEPTED
}
