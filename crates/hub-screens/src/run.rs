//! Runs the program of a screen.
//!
//! It runs in QuickJS without files, network or anything else but SQL on the databases it is for. It has a thread of
//! its own, and a query waits there for the answer. Everything one touch does is one transaction.

use std::{
    borrow::Cow,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use hub_home::{
    Home, HomeConnection,
    sql::{self, Trouble},
};
use hub_plugins::Plugins;
use hub_protocol::{
    house::Command,
    screens::{Dated, Doing, Glance, Look, Noticed},
};
use jiff::{Timestamp, ToSpan, ZonedDateTime, civil::Date, tz::TimeZone};
use rquickjs::{CatchResultExt, Context, Ctx, Exception, Function, Runtime, context::EvalOptions};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sqlx::{Connection, PgConnection};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

use crate::{ScreenError, check};

/// People wait for it, so a screen that takes longer is broken.
const LONGEST: Duration = Duration::from_secs(10);
const LONGEST_STATEMENT: Duration = Duration::from_secs(5);
const MEMORY: usize = 64 * 1024 * 1024;
/// How many tabs are tried out before a screen is saved.
const MOST_TABS: usize = 12;
const MOST_ROWS: usize = 5000;
/// Making a restore point disconnects everybody for a moment. Nothing has happened then, so it is done again.
const TRIES: u32 = 4;

/// The databases a screen works with.
#[derive(Clone, Copy)]
pub struct Reach<'a> {
    /// Where the screen itself is kept, and all it can change.
    pub own: &'a Home,
    /// What a private screen can read as well. A shared one has nothing here, because then somebody could see through
    /// it what others keep to themselves.
    pub family: Option<&'a Home>,
    /// The house that it can switch things in. Nothing in a chat with guests.
    pub house: Option<&'a Plugins>,
}

/// Who looks, and from where.
#[derive(Clone)]
pub struct Viewer {
    pub id: Uuid,
    pub name: String,
    pub zone: TimeZone,
}

pub enum Task {
    Look,
    Glance,
    /// What it puts into the calendar from the first to the last day, both included.
    Calendar(Date, Date),
    /// What it points out to whoever looks.
    Notices,
    Act(Doing),
    /// Does these one after another, looks after each of them, and takes everything back.
    Try(Vec<Attempt>),
}

pub struct Attempt {
    pub doing: Doing,
    /// Does it to the thing with these words on the screen, with what the screen would pass on for it.
    pub on: Option<String>,
}

#[derive(Default)]
pub struct Result {
    /// One, except for [`Task::Try`], which starts with how things are before.
    pub looks: Vec<Look>,
    pub glance: Option<Glance>,
    pub dated: Vec<Dated>,
    pub noticed: Vec<Noticed>,
    /// What the apps would leave out without a word. Only [`Task::Try`] looks for it.
    pub doubts: Vec<String>,
}

/// Runs it once.
pub async fn run(
    reach: Reach<'_>,
    code: &str,
    viewer: &Viewer,
    state: Map<String, Value>,
    task: Task,
) -> std::result::Result<Result, ScreenError> {
    let now = Timestamp::now();
    let about = json!({
        "me": { "id": viewer.id, "name": viewer.name },
        "today": now.to_zoned_datetime(viewer.zone.clone()).date().to_string(),
        "now": now.to_string(),
        "shared": reach.family.is_none(),
        "state": state,
    });
    let task = Arc::new(task);
    let mut tries = 0;
    loop {
        tries += 1;
        match once(reach, code, &about, &task).await {
            Err(Failure::Home(trouble)) if trouble.is_disconnect() && tries < TRIES => {}
            Err(Failure::Home(trouble)) => {
                let is_away = trouble.is_disconnect();
                return Err(match trouble {
                    // Nothing is wrong with the program.
                    Trouble::Home(error) => ScreenError::Home(error),
                    Trouble::Database(error) if is_away => ScreenError::Database(error),
                    trouble => ScreenError::Broken(trouble.to_string()),
                });
            }
            Err(Failure::Refused(words)) => return Err(ScreenError::Refused(words)),
            Err(Failure::Program(problem)) => return Err(ScreenError::Broken(problem)),
            Ok(Seen { refused: Some(words), .. }) => return Err(ScreenError::Refused(words)),
            Ok(seen) => return check::read(seen, matches!(*task, Task::Try(_))),
        }
    }
}

enum Failure {
    /// The database was not there.
    Home(Trouble),
    /// Something is wrong with the program, in words for whoever wrote it.
    Program(String),
    /// Words for people.
    Refused(String),
}

impl<E: Into<Trouble>> From<E> for Failure {
    fn from(error: E) -> Self {
        Self::Home(error.into())
    }
}

/// What the program returned, as it is.
#[derive(Default)]
pub struct Seen {
    pub looks: Vec<Value>,
    pub glance: Option<Value>,
    pub dated: Option<Value>,
    pub noticed: Option<Value>,
    pub said: Option<String>,
    /// Why the program did not do what somebody asked for, in its own words for them.
    pub refused: Option<String>,
    /// What is behind the tabs. It only has to work.
    pub behind: Vec<Value>,
    /// Events, photos and files that it shows and that are not there.
    pub missing: Vec<Uuid>,
}

async fn once(reach: Reach<'_>, code: &str, about: &Value, task: &Arc<Task>) -> std::result::Result<Seen, Failure> {
    let changes = matches!(**task, Task::Act(_) | Task::Try(_));
    let mut own = open(reach.own).await?;
    let mut family = match reach.family {
        Some(home) => Some(open(home).await?),
        None => None,
    };
    let mut own_tx = own.begin_with(if changes { "begin" } else { "begin read only" }).await?;
    let mut family_tx = match &mut family {
        Some(family) => Some(family.begin_with("begin read only").await?),
        None => None,
    };

    let (queries, mut incoming) = mpsc::unbounded_channel::<Query>();
    // Tells the thread to give up when nobody waits for it any more.
    let abandoned = Arc::new(AtomicBool::new(false));
    let _abandon = SetOnDrop(abandoned.clone());
    let (code, about, given) = (code.to_owned(), about.to_string(), task.clone());
    let mut program = tokio::task::spawn_blocking(move || execute(&code, &about, &given, queries, abandoned));
    let mut lost = None;
    let mut orders = Vec::new();
    let result = loop {
        tokio::select! {
            Some(query) = incoming.recv() => {
                if query.place == "device" {
                    let order = if changes { order(reach.house, &query.input).await } else {
                        Err("A screen can only use devices inside an action".into())
                    };
                    let _ = query.reply.send(order.map(|order| {
                        orders.push(order);
                        "null".into()
                    }));
                    continue;
                }
                let connection = match query.place.as_str() {
                    "own" => Some(&mut *own_tx),
                    _ => family_tx.as_deref_mut(),
                };
                let answer = match connection {
                    Some(connection) => answer(connection, &query.input).await,
                    None => Err(Trouble::Other("A shared screen only has sql, which works with the home database".into())),
                };
                let answer = answer.map_err(|trouble| {
                    let words = trouble.to_string();
                    if trouble.is_disconnect() {
                        lost = Some(trouble);
                    }
                    words
                });
                let _ = query.reply.send(answer);
            }
            result = &mut program => break result,
        }
    };
    if let Some(trouble) = lost {
        return Err(Failure::Home(trouble));
    }
    let mut seen = result.map_err(|error| Failure::Program(error.to_string()))?.map_err(Failure::Program)?;
    if matches!(**task, Task::Try(_)) {
        let mut things = Vec::new();
        seen.looks.iter().chain(&seen.behind).for_each(|look| referred_to(&look["parts"], &mut things));
        for connection in std::iter::once(&mut *own_tx).chain(family_tx.as_deref_mut()) {
            if things.is_empty() {
                break;
            }
            // The AI can reshape these databases, and then this cannot tell.
            let there = sqlx::query_scalar("select id from entities where id = any($1)").bind(&things);
            let Ok(there) = there.fetch_all(connection).await else { return Ok(seen) };
            things.retain(|id: &Uuid| !there.contains(id));
        }
        seen.missing = things;
    }
    if matches!(**task, Task::Act(_)) && seen.refused.is_none() {
        // First, because if a door is blocked nothing else should look as if it were open.
        for (device, command) in orders {
            let Some(house) = reach.house else { continue };
            house.use_device(device, command, false).await.map_err(|error| Failure::Refused(error.to_string()))?;
        }
        own_tx.commit().await?;
    }
    Ok(seen)
}

/// Something for a device to do, once the program is through. Says right away if it cannot.
async fn order(house: Option<&Plugins>, input: &str) -> std::result::Result<(Uuid, Command), String> {
    #[derive(Deserialize)]
    struct Order {
        id: Uuid,
        #[serde(flatten)]
        command: Command,
    }
    let Order { id, command } = serde_json::from_str(input).map_err(|error| format!("use_device: {error}"))?;
    let house = house.ok_or("There are no devices here")?;
    if house.check(id, &command).await.map_err(|error| error.to_string())? {
        return Err(format!("“{}” has to be confirmed, so show the device with devices([id]) instead", command.name));
    }
    Ok((id, command))
}

/// The events, photos, files and devices that are shown by their ids.
fn referred_to(shown: &Value, found: &mut Vec<Uuid>) {
    let id = |value: &Value| value.as_str().and_then(|id| id.parse::<Uuid>().ok());
    match shown {
        Value::Array(all) => all.iter().for_each(|inside| referred_to(inside, found)),
        Value::Object(part) => {
            match part.get("part").and_then(Value::as_str) {
                Some("event") => found.extend(part.get("id").and_then(id)),
                Some("photos" | "files" | "devices") => {
                    found.extend(part.get("ids").and_then(Value::as_array).into_iter().flatten().filter_map(id))
                }
                _ => {}
            }
            part.get("parts").into_iter().for_each(|inside| referred_to(inside, found));
        }
        _ => {}
    }
}

async fn open(home: &Home) -> std::result::Result<HomeConnection, Trouble> {
    let mut connection = sql::connect(home, LONGEST_STATEMENT).await?;
    // The values below are written the way this setting has it.
    sqlx::raw_sql("set standard_conforming_strings = on").execute(&mut *connection).await?;
    Ok(connection)
}

struct Query {
    place: String,
    input: String,
    reply: oneshot::Sender<std::result::Result<String, String>>,
}

/// A template with its values, as JavaScript hands them over.
#[derive(Deserialize)]
struct Template {
    strings: Vec<String>,
    values: Vec<Value>,
}

async fn answer(connection: &mut PgConnection, input: &str) -> std::result::Result<String, Trouble> {
    let template: Template = serde_json::from_str(input).map_err(|error| Trouble::Other(error.to_string()))?;
    let statement = compose(&template.strings, &template.values).map_err(Trouble::Other)?;
    let statement = statement.trim().trim_end_matches(';');
    if !sql::starts_with(statement, &["select", "with", "values", "insert", "update", "delete", "merge"]) {
        return Err(Trouble::Other(
            "A screen can only select, insert, update and delete. Make tables with change_data before".into(),
        ));
    }
    let done = sql::execute(connection, statement, MOST_ROWS).await?;
    Ok(Value::Array(done.rows).to_string())
}

/// Puts the values into the statement as texts whose type PostgreSQL works out from where they are.
fn compose(strings: &[String], values: &[Value]) -> std::result::Result<String, String> {
    let mut statement = String::new();
    for (index, part) in strings.iter().enumerate() {
        statement.push_str(part);
        let Some(value) = values.get(index) else { continue };
        if statement.matches('\'').count() % 2 == 1 {
            let hint = "Do not put ${} between quotes. Write '%' || ${text} || '%' instead of '%${text}%'";
            return Err(hint.into());
        }
        statement.push_str(&literal(value)?);
    }
    Ok(statement)
}

fn literal(value: &Value) -> std::result::Result<String, String> {
    Ok(match value {
        Value::Null => "null".into(),
        Value::Bool(is) => is.to_string(),
        // In brackets, so that nothing in front of a minus can turn it into a comment.
        Value::Number(number) => format!("({number})"),
        Value::String(text) => quoted(text)?,
        Value::Array(items) => {
            let items = items.iter().map(element).collect::<Vec<_>>().join(",");
            quoted(&format!("{{{items}}}"))?
        }
        Value::Object(_) => quoted(&value.to_string())?,
    })
}

fn quoted(text: &str) -> std::result::Result<String, String> {
    if text.contains('\0') {
        return Err("A text contains a character that cannot be stored".into());
    }
    Ok(format!("'{}'", text.replace('\'', "''")))
}

/// One element of an array the way PostgreSQL writes it.
fn element(value: &Value) -> String {
    let text = match value {
        Value::Null => return "null".into(),
        Value::String(text) => text.clone(),
        Value::Array(items) => return format!("{{{}}}", items.iter().map(element).collect::<Vec<_>>().join(",")),
        other => other.to_string(),
    };
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

struct SetOnDrop(Arc<AtomicBool>);

impl Drop for SetOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

fn execute(
    code: &str,
    about: &str,
    task: &Task,
    queries: mpsc::UnboundedSender<Query>,
    abandoned: Arc<AtomicBool>,
) -> std::result::Result<Seen, String> {
    let runtime = Runtime::new().map_err(|error| error.to_string())?;
    runtime.set_memory_limit(MEMORY);
    runtime.set_max_stack_size(512 * 1024);
    let started = Instant::now();
    runtime.set_interrupt_handler(Some(Box::new(move || {
        started.elapsed() > LONGEST || abandoned.load(Ordering::Relaxed)
    })));
    let context = Context::full(&runtime).map_err(|error| error.to_string())?;
    let result = context.with(|ctx| start(&ctx, code, about, task, queries).catch(&ctx).map_err(|e| e.to_string()));
    match result {
        Err(_) if started.elapsed() > LONGEST => Err("It took too long".into()),
        other => other,
    }
}

fn start<'js>(
    ctx: &Ctx<'js>,
    code: &str,
    about: &str,
    task: &Task,
    queries: mpsc::UnboundedSender<Query>,
) -> rquickjs::Result<Seen> {
    let call = move |ctx: Ctx<'js>, place: String, input: String| -> rquickjs::Result<String> {
        let (reply, answer) = oneshot::channel();
        let sent = queries.send(Query { place, input, reply });
        match sent.ok().and_then(|()| answer.blocking_recv().ok()) {
            Some(Ok(rows)) => Ok(rows),
            Some(Err(problem)) => Err(Exception::throw_message(&ctx, &problem)),
            None => Err(Exception::throw_message(&ctx, "It was stopped")),
        }
    };
    ctx.globals().set("__call", Function::new(ctx.clone(), call)?)?;
    evaluate::<()>(ctx, "hub", include_str!("prelude.js"))?;
    evaluate::<()>(ctx, "hub", &format!("__hub.begin({about})"))?;
    evaluate::<()>(ctx, "screen", &complete(code))?;

    let look = || -> rquickjs::Result<Value> {
        let seen: String = evaluate(ctx, "hub", "__hub.view(view)")?;
        Ok(serde_json::from_str(&seen).unwrap_or_default())
    };
    let act = |doing: &Doing| -> rquickjs::Result<Answer> {
        let doing = json!(doing);
        let act = format!("__hub.act({doing}, typeof actions === 'undefined' ? null : actions)");
        let answer: String = evaluate(ctx, "hub", &act)?;
        Ok(serde_json::from_str(&answer).unwrap_or_default())
    };
    let calendar = |from: Date, to: Date| -> rquickjs::Result<Option<Value>> {
        let ask = format!("typeof calendar === 'function' ? __hub.calendar(calendar, '{from}', '{to}') : 'null'");
        let dated: String = evaluate(ctx, "hub", &ask)?;
        Ok(serde_json::from_str(&dated).ok().filter(|dated: &Value| !dated.is_null()))
    };
    let notices = || -> rquickjs::Result<Option<Value>> {
        let noticed: String = evaluate(ctx, "hub", "typeof notices === 'function' ? __hub.notices(notices) : 'null'")?;
        Ok(serde_json::from_str(&noticed).ok().filter(|noticed: &Value| !noticed.is_null()))
    };
    let mut seen = Seen::default();
    match task {
        Task::Calendar(from, to) => seen.dated = calendar(*from, *to)?,
        Task::Notices => seen.noticed = notices()?,
        Task::Look => seen.looks.push(look()?),
        Task::Glance => {
            let glance: String = evaluate(ctx, "hub", "typeof glance === 'function' ? __hub.glance(glance) : 'null'")?;
            seen.glance = serde_json::from_str(&glance).ok().filter(|glance: &Value| !glance.is_null());
        }
        Task::Act(doing) => {
            let answer = act(doing)?;
            (seen.said, seen.refused) = (answer.said, answer.refused);
            if seen.refused.is_none() {
                seen.looks.push(look()?);
            }
        }
        Task::Try(all) => {
            seen.looks.push(look()?);
            for Attempt { doing, on } in all {
                let mut doing = doing.clone();
                if let Some(words) = on {
                    let shown = seen.looks.last().and_then(|look| passed_on(&look["parts"], &doing.action, words));
                    let Some(with) = shown else {
                        let text = format!("Nothing with “{words}” on the screen offers the action {}", doing.action);
                        return Err(Exception::throw_message(ctx, &text));
                    };
                    doing.values = std::mem::replace(&mut doing.with, with);
                }
                let answer = act(&doing)?;
                let mut after = look()?;
                after["say"] = json!(answer.said.or(answer.refused));
                seen.looks.push(after);
            }
            let mut tabs = Vec::new();
            choices(&seen.looks[0]["parts"], &mut tabs);
            for (name, value) in tabs.into_iter().take(MOST_TABS) {
                let change = json!({ name.as_str(): value });
                let peek = format!("__hub.peek({change}, view)");
                let behind = evaluate::<String>(ctx, "hub", &peek)
                    .catch(ctx)
                    .map_err(|error| Exception::throw_message(ctx, &format!("When {name} is “{value}”: {error}")))?;
                seen.behind.push(serde_json::from_str(&behind).unwrap_or_default());
            }
            // Only to see that it works, with days that have something in them.
            let today = ZonedDateTime::now().date();
            seen.dated = calendar(today.saturating_sub(1.year()), today.saturating_add(1.year()))?;
            seen.noticed = notices()?;
            let _: String = evaluate(ctx, "hub", "typeof glance === 'function' ? __hub.glance(glance) : 'null'")?;
        }
    }
    Ok(seen)
}

/// Something small can also be only what there is to see, without a function around it.
fn complete(code: &str) -> Cow<'_, str> {
    let has_view =
        code.contains("function view") || code.split("view").skip(1).any(|rest| rest.trim_start().starts_with('='));
    if has_view {
        return code.into();
    }
    let is_statement = ["const ", "let ", "var ", "return ", "if ", "function "];
    if is_statement.iter().any(|word| code.trim_start().starts_with(word)) {
        format!("function view(state) {{ {code}\n}}").into()
    } else {
        format!("const view = state => [{}\n]", code.trim_end().trim_end_matches([';', ','])).into()
    }
}

/// What an action answers.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Answer {
    said: Option<String>,
    refused: Option<String>,
}

/// What the thing with these words passes on to an action. The innermost thing that has both is meant.
fn passed_on(shown: &Value, action: &str, words: &str) -> Option<Map<String, Value>> {
    let inside: Vec<&Value> = match shown {
        Value::Array(all) => all.iter().collect(),
        Value::Object(all) => all.values().collect(),
        _ => return None,
    };
    if let Some(found) = inside.iter().find_map(|inside| passed_on(inside, action, words)) {
        return Some(found);
    }
    let says = |value: &Value| value.as_str().is_some_and(|text| text.contains(words));
    let is_meant = shown.is_object()
        && inside.iter().any(|value| says(value) || value.as_array().is_some_and(|cells| cells.iter().any(says)));
    if is_meant { offered(shown, action) } else { None }
}

fn offered(shown: &Value, action: &str) -> Option<Map<String, Value>> {
    let run = &shown["run"];
    if run["action"] == action {
        return Some(run["with"].as_object().cloned().unwrap_or_default());
    }
    match shown {
        Value::Array(all) => all.iter().find_map(|inside| offered(inside, action)),
        Value::Object(all) => all.values().find_map(|inside| offered(inside, action)),
        _ => None,
    }
}

/// Every tab that can be picked. The AI only sees the first one, and mistakes hide behind the others.
fn choices(parts: &Value, found: &mut Vec<(String, String)>) {
    for part in parts.as_array().into_iter().flatten() {
        choices(&part["parts"], found);
        let (Some("tabs"), Some(name)) = (part["part"].as_str(), part["name"].as_str()) else { continue };
        for option in part["options"].as_array().into_iter().flatten() {
            if let Some(value) = option.as_str().or(option["value"].as_str()).or(option["label"].as_str()) {
                found.push((name.to_owned(), value.to_owned()));
            }
        }
    }
}

/// Runs a piece of the program. The name tells in an error where it happened.
fn evaluate<'js, T: rquickjs::FromJs<'js>>(ctx: &Ctx<'js>, name: &str, code: &str) -> rquickjs::Result<T> {
    let mut options = EvalOptions::default();
    options.filename = Some(name.into());
    ctx.eval_with_options(code, options)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn composed(strings: &[&str], values: &[Value]) -> std::result::Result<String, String> {
        compose(&strings.iter().map(|&s| s.to_owned()).collect::<Vec<_>>(), values)
    }

    #[test]
    fn values_cannot_break_out_of_a_statement() {
        let statement = composed(&["select ", ", ", ""], &[json!("'; drop table x; --"), json!(-1)]).unwrap();
        assert_eq!(statement, "select '''; drop table x; --', (-1)");
        assert_eq!(
            composed(&["= any(", ")"], &[json!(["a\"b", "c\\'d", null])]).unwrap(),
            r#"= any('{"a\"b","c\\''d",null}')"#
        );
        assert!(composed(&["like '%", "%'"], &[json!("x")]).unwrap_err().contains("quotes"));
        assert!(composed(&["", ""], &[json!("a\0")]).is_err());
    }

    fn look(code: &str) -> std::result::Result<Vec<Value>, String> {
        let (queries, mut incoming) = mpsc::unbounded_channel::<Query>();
        std::thread::spawn(move || {
            while let Some(query) = incoming.blocking_recv() {
                query.reply.send(Ok(r#"[{"id":1,"name":"Milk"}]"#.into())).unwrap();
            }
        });
        let about = r#"{"me":{"name":"Emil"},"today":"2026-12-24","state":{"tab":"a"}}"#;
        let doing = Doing { action: "say".into(), with: Map::new(), values: Map::new() };
        execute(code, about, &Task::Try(vec![Attempt { doing, on: None }]), queries, Arc::default())
            .map(|seen| seen.looks)
    }

    #[test]
    fn trials_find_things_by_their_words() {
        let parts = json!([
            { "part": "list", "title": "Milk and more", "items": [
                { "title": "Bread", "check": { "run": { "action": "tick", "with": { "id": 1 } } } },
                { "title": "Milk", "buttons": [{ "label": "x", "press": { "run": { "action": "drop" } } }],
                  "check": { "run": { "action": "tick", "with": { "id": 2 } } } }
            ] },
            { "part": "table", "rows": [{ "cells": ["Eggs", "12"], "press": { "run": { "action": "tick" } } }] }
        ]);
        let found = |action, words| passed_on(&parts, action, words).map(|with| json!(with));
        assert_eq!(found("tick", "Milk"), Some(json!({ "id": 2 })));
        assert_eq!(found("drop", "Milk"), Some(json!({})));
        assert_eq!(found("tick", "Eggs"), Some(json!({})));
        assert_eq!(found("tick", "Butter"), None);
    }

    #[test]
    fn things_with_a_day_go_into_the_calendar() {
        let code = "const view = () => []; const actions = { move() {} };
            function calendar(from, to) { return [null, [{ title: from, day: to, time: '17:00', move: 'move' }]] }";
        let task = Task::Calendar("2026-12-01".parse().unwrap(), "2026-12-31".parse().unwrap());
        let seen = execute(code, "{}", &task, mpsc::unbounded_channel().0, Arc::default()).unwrap();
        let dated = check::read(seen, false).unwrap().dated;
        assert_eq!((dated[0].item.title.as_str(), dated[0].day.to_string()), ("2026-12-01", "2026-12-31".into()));
        assert!(dated[0].time.is_some_and(|time| time.hour() == 17) && dated[0].to_move.is_some());
    }

    #[test]
    fn small_ones_need_no_function() {
        let title = |code: &str| {
            let seen = execute(code, "{}", &Task::Look, mpsc::unbounded_channel().0, Arc::default()).unwrap();
            seen.looks[0]["parts"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|part| part["text"].as_str().map(str::to_owned))
                .collect::<Vec<_>>()
        };
        assert_eq!(title("'one', text('two');"), ["one", "two"]);
        assert_eq!(title("text('\u{1f600}'.slice(0, 1) + 'half an emoji')"), ["\u{fffd}half an emoji"]);
        assert_eq!(title("[heading('one'), text(\"what the view\")]"), ["one", "what the view"]);
        assert_eq!(title("const n = 2;\nreturn [`${n} // of them`]"), ["2 // of them"]);
        assert_eq!(title("let view = () => 'one'"), ["one"]);
    }

    #[test]
    fn a_program_makes_parts_and_runs_actions() {
        let looks = look(
            "const view = state => [`Hi ${me.name}`, null, [list(sql`select`.map(r => ({ title: r.name, press: 'say' })))],
                day(today), day('2026-12-26'), day('2027-02-01'), state.said];
             const actions = { say(input, state) { state.said = 'yes'; return 'Done' } };",
        )
        .unwrap();
        let texts = |look: &Value| {
            let parts = look["parts"].as_array().unwrap().iter();
            parts.filter_map(|part| part["text"].as_str().map(str::to_owned)).collect::<Vec<_>>()
        };
        assert_eq!(texts(&looks[0]), ["Hi Emil", "Today", "Saturday", "1 Feb 2027"]);
        assert_eq!(texts(&looks[1]).last().unwrap(), "yes");
        assert_eq!(looks[1]["say"], "Done");
        assert_eq!(looks[0]["parts"][1]["items"][0]["press"]["run"]["action"], "say");
        let wrong = look("const view = () => [\n  nope()\n]").unwrap_err();
        assert!(wrong.contains("nope") && wrong.contains("screen:2"), "{wrong}");
        // Mistakes behind a tab nobody opened yet are found too.
        let tabs = "const view = s => [tabs('look', ['A', 'B']), s.look === 'B' ? oops() : 'fine'];
                    const actions = { say() { throw new Error('Not today') } };";
        let wrong = look(tabs).unwrap_err();
        assert!(wrong.contains("“B”") && wrong.contains("oops"), "{wrong}");
        // What a program says on purpose is not a mistake.
        let no = look(&tabs.replace("oops()", "(1234567.5).toLocaleString('en')")).unwrap();
        assert_eq!(no[1]["say"], "Not today");
        assert!(look("const view = () => typeof fetch + typeof require + typeof __call; const actions = {}").is_err());
    }
}
