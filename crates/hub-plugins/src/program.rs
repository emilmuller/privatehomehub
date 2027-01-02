//! Runs the program of a plugin.
//!
//! It runs in QuickJS, which has no files, no network and nothing of the hub. What it can do goes through one door,
//! [`Host::call`], and waits there for the answer. That keeps programs simple enough for an AI to write them well: they
//! read from top to bottom, and nothing happens in between. Each run has a thread of its own for that.

use std::{
    collections::{HashMap, VecDeque},
    future::Future,
    sync::Arc,
    time::{Duration, Instant},
};

use hub_words::cut;
use jiff::{
    RoundMode, Timestamp, Unit, ZonedDateTime,
    civil::{DateTime, DateTimeRound},
    tz::TimeZone,
};
use parking_lot::{Mutex, RwLock};
use rquickjs::{CatchResultExt, Context, Ctx, Function, Runtime, context::EvalOptions};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};
use tokio::{runtime::Handle, sync::oneshot};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::{
    manifest::Manifest,
    outside::{Asked, Doors, Line, Said, Secrets, proof},
    tables::{TableError, Tables, is_name},
};

/// Between two calls. A program that computes for longer has lost its way.
const LONGEST_THOUGHT: Duration = Duration::from_secs(10);
const MEMORY: usize = 64 * 1024 * 1024;
const MOST_LINES: usize = 8;
const LONGEST_WAIT: f64 = 3600.;
/// Notes that are kept.
const NOTES: usize = 60;
const LONGEST_NOTE: usize = 600;

/// What a plugin noted lately, the oldest first.
#[derive(Clone, Default)]
pub struct Log(Arc<Mutex<VecDeque<String>>>);

impl Log {
    pub fn note(&self, words: &str) {
        let mut notes = self.0.lock();
        if notes.len() == NOTES {
            notes.pop_front();
        }
        let words = cut(words, LONGEST_NOTE);
        notes.push_back(format!("{} {words}", Timestamp::now().strftime("%H:%M:%S")));
    }

    pub fn read(&self) -> Vec<String> {
        self.0.lock().iter().cloned().collect()
    }
}

pub type SharedSecrets = Arc<RwLock<Secrets>>;

/// Everything a program has to do with.
#[derive(Clone)]
pub struct World {
    pub doors: Doors,
    pub secrets: SharedSecrets,
    /// What was entered and is no secret.
    pub settings: Map<String, Value>,
    /// None while signing in, because the plugin is not there yet.
    pub tables: Option<Arc<Tables>>,
    pub log: Log,
    pub zone: TimeZone,
    /// Hears about what the program wants to keep.
    pub keep: Arc<dyn Fn(&str, Option<&str>) -> Result<(), String> + Send + Sync>,
    /// Hears that the program gets somewhere.
    pub works: Arc<dyn Fn() + Send + Sync>,
}

pub enum Task {
    SignIn,
    KeepUp,
    Control { device: Value, command: String, to: Value },
    Act { action: String, input: Value },
}

/// How a run ended.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Done(Value),
    /// Somebody has to enter something.
    Asks {
        setting: String,
        why: String,
    },
    /// The other side does not want to or cannot, in words for people.
    Refused {
        why: String,
        /// The program knows in how many seconds it is worth another try.
        again: Option<f64>,
    },
    /// A mistake in the program, in words for whoever wrote it.
    Broken(String),
    Stopped,
}

impl Outcome {
    pub fn refused(why: &str) -> Self {
        Self::Refused { why: why.into(), again: None }
    }
}

/// Reads what a program says about itself, without letting it do anything.
pub async fn read(code: String, only_public: bool) -> Result<Manifest, String> {
    if code.len() > 200_000 {
        return Err("The program is too long".into());
    }
    let read = move || {
        let runtime = runtime(Arc::new(Mutex::new(Instant::now())), CancellationToken::new(), None)?;
        let context = Context::full(&runtime).map_err(|error| error.to_string())?;
        context.with(|ctx| {
            let no = |_: String, _: String| {
                json!({ "bad": "Do this inside a function. Nothing works while the program is only read" }).to_string()
            };
            let about = || -> rquickjs::Result<String> {
                prepare(&ctx, Function::new(ctx.clone(), no)?, &Map::new(), &code)?;
                evaluate(
                    &ctx,
                    "hub",
                    "__hub.about(typeof plugin === 'undefined' ? {} : plugin, {
                         sign_in: typeof sign_in === 'function', keep_up: typeof keep_up === 'function',
                         control: typeof control === 'function',
                         actions: typeof actions === 'undefined' ? [] : Object.keys(actions) })",
                )
            };
            about().catch(&ctx).map_err(|error| error.to_string())
        })
    };
    let said = tokio::task::spawn_blocking(read).await.map_err(|error| error.to_string())??;
    Manifest::read(&said, only_public)
}

/// Runs a task to its end. It ends early when `stop` says so or the time is over.
pub async fn run(
    code: Arc<str>,
    world: World,
    task: Task,
    stop: CancellationToken,
    limit: Option<Duration>,
) -> Outcome {
    let (done, outcome) = oneshot::channel();
    let ends = limit.map(|limit| tokio::time::Instant::now() + limit);
    // Whoever waited for this may be gone, and then it should be over as well.
    let stop = stop.child_token();
    let _guard = stop.clone().drop_guard();
    let handle = Handle::current();
    let thread = std::thread::Builder::new().name("plugin".into()).stack_size(2 * 1024 * 1024);
    let started = thread.spawn(move || {
        let _ = done.send(execute(&code, world, &task, handle, stop, ends));
    });
    if let Err(error) = started {
        tracing::error!("There is no thread for a plugin: {error}");
        return Outcome::refused("The hub is too busy");
    }
    outcome.await.unwrap_or_else(|_| Outcome::Broken("The program crashed".into()))
}

fn runtime(
    busy_since: Arc<Mutex<Instant>>,
    stop: CancellationToken,
    ends: Option<tokio::time::Instant>,
) -> Result<Runtime, String> {
    let runtime = Runtime::new().map_err(|error| error.to_string())?;
    runtime.set_memory_limit(MEMORY);
    runtime.set_max_stack_size(512 * 1024);
    runtime.set_interrupt_handler(Some(Box::new(move || {
        let since = *busy_since.lock();
        let is_late = ends.is_some_and(|ends| ends <= tokio::time::Instant::now());
        stop.is_cancelled() || is_late || since.elapsed() > LONGEST_THOUGHT
    })));
    Ok(runtime)
}

fn prepare<'js>(
    ctx: &Ctx<'js>,
    call: Function<'js>,
    settings: &Map<String, Value>,
    code: &str,
) -> rquickjs::Result<()> {
    ctx.globals().set("__call", call)?;
    evaluate::<()>(ctx, "hub", &format!("globalThis.settings = {}", json!(settings)))?;
    evaluate::<()>(ctx, "hub", include_str!("prelude.js"))?;
    evaluate::<()>(ctx, "plugin", code)
}

/// Runs a piece of the program. The name tells in an error where it happened.
fn evaluate<'js, T: rquickjs::FromJs<'js>>(ctx: &Ctx<'js>, name: &str, code: &str) -> rquickjs::Result<T> {
    let mut options = EvalOptions::default();
    options.filename = Some(name.into());
    ctx.eval_with_options(code, options)
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Answer {
    done: Value,
    asks: Option<Asks>,
    refused: Option<String>,
    again: Option<f64>,
}

#[derive(Deserialize)]
struct Asks {
    #[serde(default)]
    setting: String,
    why: String,
}

fn execute(
    code: &str,
    world: World,
    task: &Task,
    handle: Handle,
    stop: CancellationToken,
    ends: Option<tokio::time::Instant>,
) -> Outcome {
    let busy_since = Arc::new(Mutex::new(Instant::now()));
    let secrets = world.secrets.clone();
    let hide = |text: &str| secrets.read().hide(text);
    let mut settings = world.settings.clone();
    for name in secrets.read().names() {
        settings.insert(name.into(), Secrets::mark(name).into());
    }
    let does = match task {
        Task::SignIn => "sign_in()".to_owned(),
        Task::KeepUp => "keep_up()".into(),
        Task::Control { device, command, to } => format!("control({device}, {}, {to})", json!(command)),
        Task::Act { action, input } => format!("actions[{}]({input})", json!(action)),
    };
    let result = (|| {
        let runtime = runtime(busy_since.clone(), stop.clone(), ends)?;
        let context = Context::full(&runtime).map_err(|error| error.to_string())?;
        let host = Host { world, handle, stop: stop.clone(), ends, lines: HashMap::new(), next: 0, busy_since };
        let host = Mutex::new(host);
        let call = move |what: String, input: String| -> String {
            let mut host = host.lock();
            host.call(&what, &input)
        };
        context.with(|ctx| {
            let run = || -> rquickjs::Result<String> {
                prepare(&ctx, Function::new(ctx.clone(), call)?, &settings, code)?;
                evaluate(&ctx, "hub", &format!("__hub.run(() => {does})"))
            };
            run().catch(&ctx).map_err(|error| error.to_string())
        })
    })();
    if stop.is_cancelled() {
        return Outcome::Stopped;
    }
    let is_late = ends.is_some_and(|ends| ends <= tokio::time::Instant::now());
    match result {
        Ok(answer) => {
            let Answer { done, asks, refused, again } = serde_json::from_str(&answer).unwrap_or_default();
            match (asks, refused) {
                (Some(Asks { setting, why }), _) => Outcome::Asks { setting, why: hide(&why) },
                (None, Some(words)) => Outcome::Refused { why: hide(&words), again },
                (None, None) => Outcome::Done(done),
            }
        }
        Err(_) if is_late => Outcome::refused("It took too long"),
        Err(problem) => Outcome::Broken(hide(&problem)),
    }
}

/// Why a call did not work.
enum No {
    /// The program did something wrong.
    Bad(String),
    /// Somebody else did not do their part.
    Outside(String),
}

impl From<TableError> for No {
    fn from(error: TableError) -> Self {
        match error {
            TableError::Wrong(words) => Self::Bad(words),
            TableError::Home(error) => {
                tracing::error!("A plugin cannot write down what it knows: {error}");
                Self::Outside("The hub could not write it down".into())
            }
        }
    }
}

/// The hub as the program sees it.
struct Host {
    world: World,
    handle: Handle,
    stop: CancellationToken,
    ends: Option<tokio::time::Instant>,
    lines: HashMap<u32, Line>,
    next: u32,
    busy_since: Arc<Mutex<Instant>>,
}

impl Host {
    fn call(&mut self, what: &str, input: &str) -> String {
        let answer = match self.answer(what, input) {
            Ok(good) => json!({ "good": good }),
            Err(No::Bad(why)) => json!({ "bad": why }),
            Err(No::Outside(why)) => json!({ "outside": why }),
        };
        *self.busy_since.lock() = Instant::now();
        answer.to_string()
    }

    /// Waits for it, unless the program should stop. The interruption right after that is what really ends it.
    fn wait_for<T>(&self, does: impl Future<Output = Result<T, No>>) -> Result<T, No> {
        let ends = self.ends.unwrap_or_else(|| tokio::time::Instant::now() + Duration::from_secs(365 * 24 * 3600));
        self.handle.block_on(async {
            tokio::select! {
                biased;
                () = self.stop.cancelled() => Err(No::Outside("It was stopped".into())),
                () = tokio::time::sleep_until(ends) => Err(No::Outside("It took too long".into())),
                done = does => done,
            }
        })
    }

    fn secrets(&self) -> Secrets {
        self.world.secrets.read().clone()
    }

    fn answer(&mut self, what: &str, input: &str) -> Result<Value, No> {
        let doors = self.world.doors.clone();
        let secrets = self.secrets();
        match what {
            "request" => {
                let asked: Asked = read_input(input)?;
                self.wait_for(async { doors.request(asked, &secrets).await.map_err(No::Outside) })
            }
            "connect" => {
                #[derive(Deserialize)]
                struct Open {
                    address: String,
                    headers: Map<String, Value>,
                }
                let open: Open = read_input(input)?;
                if self.lines.len() >= MOST_LINES {
                    return Err(No::Bad("Close the sockets that are not needed any more".into()));
                }
                let connect = doors.connect(&open.address, &open.headers, &secrets);
                let line = self.wait_for(async { connect.await.map_err(No::Outside) })?;
                self.next += 1;
                self.lines.insert(self.next, line);
                Ok(self.next.into())
            }
            "send" | "receive" | "close" => self.on_a_line(what, input, &secrets),
            "save" | "replace" | "remove" | "rows" => self.on_a_table(what, input),
            "keep" => {
                #[derive(Deserialize)]
                struct Keep {
                    name: String,
                    value: Value,
                }
                let Keep { name, value } = read_input(input)?;
                if !is_name(&name) {
                    return Err(No::Bad(format!("Nothing can be kept as “{name}”")));
                }
                let value = match value {
                    Value::Null => None,
                    Value::String(text) => Some(text),
                    other => Some(other.to_string()),
                };
                (self.world.keep)(&name, value.as_deref()).map_err(No::Outside)?;
                let mut known = self.world.secrets.write();
                Ok(match value {
                    Some(value) => {
                        known.put(&name, Zeroizing::new(value));
                        Secrets::mark(&name).into()
                    }
                    None => {
                        known.remove(&name);
                        Value::Null
                    }
                })
            }
            "wait" => {
                #[derive(Deserialize)]
                struct Wait {
                    seconds: f64,
                }
                let Wait { seconds } = read_input(input)?;
                let wait = tokio::time::Duration::from_secs_f64(seconds.clamp(0., LONGEST_WAIT));
                self.wait_for(async {
                    tokio::time::sleep(wait).await;
                    Ok(Value::Null)
                })
            }
            "proof" => Ok(proof()),
            "today" => Ok(ZonedDateTime::now().with_time_zone(self.world.zone.clone()).date().to_string().into()),
            "local_time" => {
                let at: Timestamp = read_input(input)?;
                // Never later than it is, or what begins now would be something that is planned.
                let seconds = DateTimeRound::new().smallest(Unit::Second).mode(RoundMode::Trunc);
                Ok(at
                    .to_zoned_datetime(self.world.zone.clone())
                    .datetime()
                    .round(seconds)
                    .unwrap_or_default()
                    .to_string()
                    .into())
            }
            "moment" => {
                // What some services send has a `Z` at the end and is still meant by the clock at home.
                let at: String = read_input(input)?;
                let at: DateTime = at
                    .trim_end_matches('Z')
                    .parse()
                    .map_err(|error| No::Bad(format!("“{at}” isn't a time like 2026-12-31T18:30: {error}")))?;
                let at = at.to_zoned_datetime(self.world.zone.clone()).map_err(|error| No::Bad(error.to_string()))?;
                Ok(at.timestamp().to_string().into())
            }
            "log" => {
                let words: String = read_input(input)?;
                self.world.log.note(&secrets.hide(&words));
                Ok(Value::Null)
            }
            _ => Err(No::Bad(format!("There is no {what}"))),
        }
    }

    fn on_a_line(&mut self, what: &str, input: &str, secrets: &Secrets) -> Result<Value, No> {
        #[derive(Deserialize)]
        struct OnLine {
            line: u32,
            seconds: Option<f64>,
            #[serde(flatten)]
            said: Said,
        }
        let OnLine { line: number, seconds, said } = read_input(input)?;
        // Taken out, so that a connection that is lost is gone.
        let Some(mut line) = self.lines.remove(&number) else {
            return Err(No::Outside("The connection is closed".into()));
        };
        let answer = match what {
            "send" => {
                self.wait_for(async { line.send(said, secrets).await.map_err(No::Outside) }).map(|()| Value::Null)
            }
            "receive" => {
                let wait = Duration::from_secs_f64(seconds.unwrap_or(60.).clamp(0., LONGEST_WAIT));
                self.wait_for(async { line.receive(wait).await.map_err(No::Outside) }).map(Value::from)
            }
            _ => {
                return self.wait_for(async {
                    line.close().await;
                    Ok(Value::Null)
                });
            }
        }?;
        self.lines.insert(number, line);
        Ok(answer)
    }

    fn on_a_table(&self, what: &str, input: &str) -> Result<Value, No> {
        #[derive(Deserialize)]
        struct OnTable {
            table: String,
            #[serde(default)]
            rows: Vec<Map<String, Value>>,
            #[serde(default)]
            keys: Vec<Value>,
        }
        let OnTable { table, rows, keys } = read_input(input)?;
        let Some(tables) = &self.world.tables else {
            return Err(No::Bad("sign_in only signs in. Save things in keep_up".into()));
        };
        let answer = self.wait_for(async {
            Ok(match what {
                "save" => tables.save(&table, rows).await.map(|()| Value::Null)?,
                "replace" => tables.replace(&table, rows).await.map(|()| Value::Null)?,
                "remove" => tables.remove(&table, keys).await.map(|()| Value::Null)?,
                _ => tables.rows(&table).await?.into(),
            })
        })?;
        if what != "rows" {
            (self.world.works)();
        }
        Ok(answer)
    }
}

fn read_input<T: DeserializeOwned>(input: &str) -> Result<T, No> {
    serde_json::from_str(input).map_err(|error| No::Bad(format!("This does not fit: {error}")))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::outside::Clients;

    fn world() -> World {
        let mut secrets = Secrets::default();
        secrets.put("token", Zeroizing::new("abc-12345".into()));
        World {
            doors: Doors::new(Clients::new(true, BTreeMap::new()).unwrap(), vec![], vec![]),
            secrets: Arc::new(RwLock::new(secrets)),
            settings: Map::new(),
            tables: None,
            log: Log::default(),
            zone: TimeZone::UTC,
            keep: Arc::new(|_, _| Ok(())),
            works: Arc::new(|| {}),
        }
    }

    async fn does(code: &str) -> Outcome {
        let code = format!("function sign_in() {{ {code} }}");
        run(code.into(), world(), Task::SignIn, CancellationToken::new(), Some(Duration::from_secs(5))).await
    }

    #[tokio::test]
    async fn a_program_ends_in_one_of_a_few_ways() {
        assert_eq!(does("return 'Bob'").await, Outcome::Done(json!("Bob")));
        assert_eq!(does("throw new Error('The door is blocked')").await, Outcome::refused("The door is blocked"));
        let asks = Outcome::Asks { setting: "code".into(), why: "What does it say?".into() };
        assert_eq!(does("ask_for('code', 'What does it say?')").await, asks);
        let later = Outcome::Refused { why: "Too many requests".into(), again: Some(3600.) };
        assert_eq!(does("try_later(3600, 'Too many requests')").await, later);
        for broken in ["nothing.at.all", "save('devices', {})", "return (async () => 1)()", "keep('a b', 1)"] {
            assert!(matches!(does(broken).await, Outcome::Broken(_)), "{broken}");
        }
        assert!(
            matches!(does("get('https://example.com/')").await, Outcome::Refused { why, .. } if why.contains("reaches"))
        );
    }

    #[tokio::test]
    async fn a_program_does_not_see_or_tell_secrets() {
        let known = does("keep('other', 'xyz-78901'); return [settings.token, settings.other]").await;
        assert_eq!(known, Outcome::Done(json!([Secrets::mark("token"), Secrets::mark("other")])));
        let world = world();
        let code = "function sign_in() { log('It is abc-12345'); throw new Error('abc-12345 is wrong') }";
        let ended = run(code.into(), world.clone(), Task::SignIn, CancellationToken::new(), None).await;
        assert_eq!(ended, Outcome::refused(&format!("{} is wrong", Secrets::mark("token"))));
        assert!(!world.log.read()[0].contains("abc-12345"));
    }

    #[tokio::test]
    async fn a_program_can_be_stopped_wherever_it_is() {
        for code in ["for (;;) {}", "for (;;) { try { wait(1000) } catch {} }"] {
            let stop = CancellationToken::new();
            let code = format!("function sign_in() {{ {code} }}");
            let running = tokio::spawn(run(code.into(), world(), Task::SignIn, stop.clone(), None));
            tokio::time::sleep(Duration::from_millis(100)).await;
            stop.cancel();
            assert_eq!(running.await.unwrap(), Outcome::Stopped);
        }
        let code = "function sign_in() { for (;;) { try { wait(1000) } catch {} } }";
        let late = run(code.into(), world(), Task::SignIn, CancellationToken::new(), Some(Duration::from_millis(100)));
        assert_eq!(late.await, Outcome::refused("It took too long"));
    }

    #[tokio::test]
    async fn a_program_says_what_it_is() {
        let read = |code: &str| read(code.to_owned(), true);
        let good = read(
            "const plugin = { name: 'Post', icon: 'mail', about: 'Knows where parcels are.', reaches: ['api.example.com'],
                settings: [field('key', 'Key', { kind: 'secret' })],
                tables: { parcels: { about: 'Parcels.', columns: { carrier: 'text' } } },
                actions: { track: { about: 'Follows one.' } } };
             const actions = { track() {} };
             function keep_up() {}",
        );
        let good = good.await.unwrap();
        assert!(good.has.keep_up && !good.has.control && good.about.settings[0].label == "Key");
        for (code, why) in [
            ("const plugin = {", "invalid property"),
            ("get('/')", "inside a function"),
            ("const plugin = { name: 'A', icon: 'mail', about: 'B' }", "does nothing"),
            ("const plugin = { name: 'A', icon: 'mail', about: 'B', colour: 1 }", "colour"),
            ("const plugin = { name: 'A', icon: 'mail', about: 'B', reaches: ['192.168.1.1'] }", "public"),
            (
                "const plugin = { name: 'A', icon: 'mail', about: 'B', actions: { a: { about: 'C' } } }",
                "needs a function",
            ),
        ] {
            let error = read(code).await.unwrap_err();
            assert!(error.contains(why), "{code}: {error}");
        }
    }
}
