//! Files that use each other, in an engine of their own. What goes wrong in one group doesn't reach another one.
//!
//! QuickJS has no files, no network and no clock here. Everything that a rule does goes through one function, `call`, and
//! is only written down there. [`Engine`](crate::engine::Engine) does it when the rule is done.

use std::{
    cell::{Cell, OnceCell, RefCell},
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, HashSet},
    rc::Rc,
    time::{Duration, Instant},
};

use cpu_time::ThreadTime;
use hub_house_line::RuleFile;
use rquickjs::{
    CatchResultExt, Context, Ctx, Exception, Function, Module, Object, Persistent, Runtime,
    loader::{Loader, Resolver},
    module::Declared,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};

use crate::{
    Layout,
    engine::{Prices, Told},
    time::Time,
};

/// Code that computes for longer without a break has lost its way.
const LONGEST_THOUGHT: Duration = Duration::from_secs(5);
const MEMORY: usize = 64 * 1024 * 1024;
/// Code that gives more commands in one go has lost its way as well.
const MOST_ORDERS: usize = 1000;
const STACK: usize = 512 * 1024;
/// What modules of rules are called in the engine. The same name is in `packages/home/src/file.ts`.
const RULES: &str = "rules/";
/// What those are called that stand for a file that runs in another engine, see [`Lender`].
const OTHERS: &str = "others/";
/// The library, see `packages/home`. `npm run make` there makes these files.
const LIBRARY: [(&str, &str); 5] = [
    ("shared", include_str!("made/shared.js")),
    ("inside", include_str!("made/inside.js")),
    ("home", include_str!("made/home.js")),
    ("compiled", COMPILED),
    ("compiled/helpers/usingCtx", USING),
];
/// What the hub writes into the code of a rule, see `hub-typescript`.
const COMPILED: &str =
    "import { implement, Wait } from \"inside\";\nexport { implement };\nexport const { carry } = Wait;";

/// The engine doesn't know `using`, so the compiler writes a `try` with this instead: `u` takes something that has to be
/// disposed in the end, `e` is what went wrong, and `d` is the end.
const USING: &str = r#"const nothing = {};
export default () => {
  const ends = [];
  return {
    e: nothing,
    u(value) {
      if (value == null) return value;
      const end = value[Symbol.dispose];
      if (typeof end !== "function") throw new TypeError("“using” needs something with [Symbol.dispose].");
      ends.push(() => end.call(value));
      return value;
    },
    d() {
      let error = this.e;
      for (let end; (end = ends.pop()); ) try { end(); } catch (next) { if (error === nothing) error = next; }
      if (error !== nothing) throw error;
    },
  };
};"#;

/// Has the code see the time that is played, wherever it asks for it.
const PLAYED: &str = r#"export default (now) => {
  const Real = Date;
  globalThis.Date = class Date extends Real {
    constructor(...given) {
      if (given.length) super(...given);
      else super(Date.now());
    }
    static now() { return Number(now("now", "[]")); }
  };
};"#;

/// Something that the code did.
#[derive(Debug)]
pub(crate) struct Did {
    pub what: String,
    pub given: Vec<Value>,
}

/// How a device is now, for all groups that want to hear of it.
pub(crate) struct News {
    pub told: Told,
    /// When each part last changed in something that is true or false, by its key.
    pub since: BTreeMap<String, i64>,
    /// Made when the first group wants it, because often none does.
    json: OnceCell<String>,
}

impl News {
    pub fn new(told: Told, since: BTreeMap<String, i64>) -> Rc<Self> {
        Rc::new(Self { told, since, json: OnceCell::new() })
    }

    fn json(&self) -> &str {
        #[derive(Serialize)]
        struct WithSince<'a> {
            #[serde(flatten)]
            told: &'a Told,
            since: &'a BTreeMap<String, i64>,
        }
        let made = || serde_json::to_string(&WithSince { told: &self.told, since: &self.since }).unwrap_or_default();
        self.json.get_or_init(made)
    }
}

/// Some devices as one list in JSON.
fn list<'a>(news: impl IntoIterator<Item = &'a Rc<News>>) -> String {
    let all: Vec<&str> = news.into_iter().map(|one| one.json()).collect();
    format!("[{}]", all.join(","))
}

/// What the functions that the code calls have in common with whoever runs it.
struct Shared {
    did: RefCell<Vec<Did>>,
    /// When `setTimeout` wants something, by number.
    timers: RefCell<BinaryHeap<Reverse<(Instant, u64)>>>,
    /// Those that nobody wants any more.
    unwanted: RefCell<HashSet<u64>>,
    since: Cell<Instant>,
    /// How long this thread had computed by then.
    worked: Cell<ThreadTime>,
    /// How many commands it has given since then.
    orders: Cell<usize>,
    time: Time,
    /// Promises that failed without anybody hearing of it.
    unheard: RefCell<Vec<String>>,
    /// The devices that the code hasn't heard of, because it doesn't use them by name. In a home with many devices and many
    /// automations, telling everyone everything would take longer than all the rest. None once the code has looked at all
    /// devices, and hears of each.
    others: RefCell<Option<BTreeMap<String, Rc<News>>>>,
}

/// Files that run in one engine, because they use each other. All of them are for the same people: in one engine, each file
/// could look into the others.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Together {
    pub files: Vec<RuleFile>,
    /// What these use that is for everyone.
    pub lenders: Vec<Lender>,
}

/// A file for everyone that is used by files that only some people can see. Those only get its devices and its values, from
/// one engine to the other, see `packages/home/src/others.ts`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Lender {
    pub name: String,
    /// The files that use it start again with another one.
    pub version: String,
    pub exports: Vec<String>,
}

/// What a file gives right now, by name, for the module [`OTHERS`]. None if it doesn't run.
pub(crate) type Lent = Option<Map<String, Value>>;

pub(crate) struct Group {
    pub id: u64,
    pub files: Vec<RuleFile>,
    pub lenders: Vec<Lender>,
    /// The devices that those give to these files, by id.
    borrowed: BTreeSet<String>,
    /// Why a file didn't start, by its name.
    pub problems: BTreeMap<String, String>,
    /// The ids of the devices that it has heard of by name.
    told: BTreeSet<String>,
    shared: Rc<Shared>,
    /// The two functions of the library that this calls.
    take: Persistent<Function<'static>>,
    start_file: Persistent<Function<'static>>,
    context: Context,
    /// Has to go last.
    _runtime: Runtime,
}

/// It can't go on: it has computed for too long, or has no memory any more.
#[derive(Debug)]
pub(crate) struct Broken(pub String);

struct Files(HashMap<String, String>);

impl Resolver for Files {
    fn resolve<'js>(
        &mut self,
        _: &Ctx<'js>,
        base: &str,
        name: &str,
        _: Option<rquickjs::loader::ImportAttributes<'js>>,
    ) -> rquickjs::Result<String> {
        let found = match name.strip_prefix("./") {
            Some(name) if base.starts_with(RULES) => {
                let own = format!("{RULES}{name}");
                if self.0.contains_key(&own) { own } else { format!("{OTHERS}{name}") }
            }
            Some(name) => name.trim_end_matches(".js").to_owned(),
            None => name.to_owned(),
        };
        // What the library uses inside is none of the business of a rule, also if that comes from nowhere, as with `eval`.
        let is_inside = matches!(found.as_str(), "inside" | "shared");
        let is_of_rule = base.starts_with(RULES) || !self.0.contains_key(base);
        if self.0.contains_key(&found) && !(is_inside && is_of_rule) {
            Ok(found)
        } else {
            Err(rquickjs::Error::new_resolving(base, name))
        }
    }
}

impl Loader for Files {
    fn load<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        name: &str,
        _: Option<rquickjs::loader::ImportAttributes<'js>>,
    ) -> rquickjs::Result<Module<'js, Declared>> {
        let code = self.0.get(name).ok_or_else(|| rquickjs::Error::new_loading(name))?;
        Module::declare(ctx.clone(), name, code.as_str())
    }
}

/// What has to be there before the files start.
pub(crate) struct Before<'a> {
    pub place: &'a Value,
    /// A list, see `weather.ts`.
    pub weather: &'a Value,
    /// See `electricity.ts`.
    pub electricity: &'a Value,
    pub layout: &'a Layout,
    /// All devices that aren't made in this group.
    pub devices: &'a [Rc<News>],
    /// What each of the lenders gives, by its name.
    pub lent: &'a BTreeMap<String, Lent>,
    pub offset: Rc<dyn Fn(i64) -> i32>,
    pub saved: &'a dyn Fn(&str) -> Map<String, Value>,
    pub time: &'a Time,
    /// Whether somebody wants to know what the rules will want next.
    pub looks_ahead: bool,
}

impl Group {
    /// Starts an engine with these files, each of which only uses those before it.
    pub fn start(id: u64, Together { files, lenders }: Together, before: &Before<'_>) -> Result<Self, Broken> {
        let broken = |error: rquickjs::Error| Broken(error.to_string());
        let shared = Rc::new(Shared {
            did: RefCell::default(),
            timers: RefCell::default(),
            unwanted: RefCell::default(),
            since: Cell::new(Instant::now()),
            worked: Cell::new(ThreadTime::now()),
            orders: Cell::new(0),
            time: before.time.clone(),
            unheard: RefCell::default(),
            others: RefCell::new(Some(BTreeMap::new())),
        });
        let runtime = Runtime::new().map_err(broken)?;
        runtime.set_memory_limit(MEMORY);
        runtime.set_max_stack_size(STACK);
        let watched = shared.clone();
        runtime.set_interrupt_handler(Some(Box::new(move || watched.is_lost())));
        let watched = shared.clone();
        runtime.set_host_promise_rejection_tracker(Some(Box::new(move |_, _, reason, is_heard| {
            let words = in_words(&reason);
            let mut unheard = watched.unheard.borrow_mut();
            match is_heard {
                true => {
                    if let Some(index) = unheard.iter().position(|known| *known == words) {
                        unheard.remove(index);
                    }
                }
                false => unheard.push(words),
            }
        })));
        let mut sources: HashMap<String, String> =
            LIBRARY.iter().map(|(name, code)| ((*name).to_owned(), (*code).to_owned())).collect();
        let of_home: [(&str, fn(&RuleFile) -> &[String], &str); 3] = [
            ("devices", |file| &file.devices, "deviceAs"),
            ("rooms", |file| &file.rooms, "roomAs"),
            ("floors", |file| &file.floors, "floorAs"),
        ];
        for (module, names, made_by) in of_home {
            sources.insert(module.into(), names_module(files.iter().flat_map(names), made_by));
        }
        for file in &files {
            sources.insert(format!("{RULES}{}", file.name), file.code.clone());
        }
        for lender in &lenders {
            sources.insert(format!("{OTHERS}{}", lender.name), lender.module());
        }
        runtime.set_loader(Files(sources.clone()), Files(sources));
        let context = Context::full(&runtime).map_err(broken)?;
        let offset = before.offset.clone();
        let doors = shared.clone();
        let call = move |what: String, given: String| -> Option<String> { doors.call(what, &given, &*offset) };
        let (take, start_file) = context.with(|ctx| {
            let open = || -> rquickjs::Result<_> {
                let call = Function::new(ctx.clone(), call)?;
                if before.time.is_played() {
                    run(&ctx, "played", PLAYED)?.get::<_, Function<'_>>("default")?.call::<_, ()>((call.clone(),))?;
                }
                let inside = run(&ctx, "inside", LIBRARY[1].1)?;
                inside.get::<_, Function<'_>>("connectTo")?.call::<_, ()>((call, before.looks_ahead))?;
                let save = |name| inside.get::<_, Function<'_>>(name).map(|function| Persistent::save(&ctx, function));
                Ok((save("take")?, save("startFile")?))
            };
            open().catch(&ctx).map_err(|error| Broken(error.to_string()))
        })?;
        let mut group = Self {
            id,
            files,
            lenders,
            borrowed: BTreeSet::new(),
            problems: BTreeMap::new(),
            told: BTreeSet::new(),
            shared,
            take,
            start_file,
            context,
            _runtime: runtime,
        };
        group.take::<Value>("place", &json!([before.place]))?;
        group.take::<Value>("weather", &json!([before.weather]))?;
        group.take::<Value>("electricity", &json!([before.electricity]))?;
        group.take::<Value>("arrange", &json!([before.layout]))?;
        for (file, lent) in before.lent {
            group.borrow(file, lent)?;
        }
        group.hear(before.devices)?;
        for file in group.files.clone() {
            if let Err(problem) = group.start_file(&file, before)? {
                group.problems.insert(file.name, problem);
            }
        }
        Ok(group)
    }

    /// An engine without any file, to ask the library something.
    pub fn empty() -> Result<Self, Broken> {
        let saved = |_: &str| Map::new();
        let before = Before {
            place: &Value::Null,
            weather: &json!([]),
            electricity: &json!(Prices::default()),
            layout: &Layout::default(),
            devices: &[],
            lent: &BTreeMap::new(),
            offset: Rc::new(|_| 0),
            saved: &saved,
            time: &Time::default(),
            looks_ahead: false,
        };
        Self::start(0, Together::default(), &before)
    }

    fn start_file(&mut self, file: &RuleFile, before: &Before<'_>) -> Result<Result<(), String>, Broken> {
        if let Some(missing) = file.imports.iter().find(|name| self.problems.contains_key(*name)) {
            return Ok(Err(format!("“{missing}”, which this uses, didn't start.")));
        }
        if let Some(missing) = file.imports.iter().find(|name| matches!(before.lent.get(*name), Some(None))) {
            return Ok(Err(format!("“{missing}”, which this uses, isn't running.")));
        }
        let saved = json!((before.saved)(&file.name)).to_string();
        self.begin();
        let started = self.context.with(|ctx| {
            let start = || -> rquickjs::Result<()> {
                let (name, code) = (format!("{RULES}{}", file.name), file.code.clone());
                let evaluate =
                    move |ctx: Ctx<'_>| run(&ctx, &name, &code).map(|exports| Persistent::save(&ctx, exports));
                let start = self.start_file.clone().restore(&ctx)?;
                let saved = ctx.json_parse(saved)?;
                start.call((file.name.as_str(), file.version.as_str(), saved, Function::new(ctx.clone(), evaluate)?))
            };
            start().catch(&ctx).map_err(|error| error.to_string())
        });
        self.settle()?;
        Ok(started)
    }

    /// Tells the code about devices that are new or have changed, if it wants to know. Returns whether a file uses one that is
    /// something else now.
    pub fn hear(&mut self, news: &[Rc<News>]) -> Result<bool, Broken> {
        let uses = |one: &News| {
            self.borrowed.contains(&one.told.id)
                || self.files.iter().any(|file| file.devices.contains(&one.told.known_as))
        };
        let told: Vec<&Rc<News>> = {
            let mut others = self.shared.others.borrow_mut();
            let mut is_told = |one: &&Rc<News>| {
                let (Some(others), id) = (&mut *others, &one.told.id) else { return true };
                if self.told.contains(id) || uses(one) {
                    others.remove(id);
                    return true;
                }
                others.insert(id.clone(), (*one).clone());
                false
            };
            news.iter().filter(|one| is_told(one)).collect()
        };
        if told.is_empty() {
            return Ok(false);
        }
        self.told.extend(told.iter().map(|one| one.told.id.clone()));
        let changed: Vec<String> = self.take_json("hear", format!("[{}]", list(told)))?;
        Ok(self.files.iter().flat_map(|file| &file.devices).chain(&self.borrowed).any(|name| changed.contains(name)))
    }

    /// What one of its files gives to others, if it runs. From now on, this says when something of that changes.
    pub fn lend(&mut self, lender: &Lender) -> Result<Lent, Broken> {
        self.take("lend", &json!([lender.name, lender.exports]))
    }

    /// What one of the lenders gives now.
    pub fn borrow(&mut self, file: &str, lent: &Lent) -> Result<(), Broken> {
        let Some(lent) = lent else { return Ok(()) };
        self.borrowed.extend(lent.values().filter_map(|one| Some(one.get("device")?.as_str()?.to_owned())));
        self.take::<Value>("borrow", &json!([file, lent])).map(drop)
    }

    pub fn borrows_from(&self, file: &str) -> Option<&Lender> {
        self.lenders.iter().find(|lender| lender.name == file)
    }

    /// The files of this group, to start them again.
    pub fn together(&self) -> Together {
        Together { files: self.files.clone(), lenders: self.lenders.clone() }
    }

    /// These devices don't exist any more.
    pub fn gone(&mut self, ids: &[String]) -> Result<(), Broken> {
        if let Some(others) = &mut *self.shared.others.borrow_mut() {
            others.retain(|id, _| !ids.contains(id));
        }
        let known: Vec<&String> = ids.iter().filter(|id| self.has_heard_of(id)).collect();
        if known.is_empty() {
            return Ok(());
        }
        self.take::<Value>("gone", &json!([known])).map(drop)
    }

    /// Something happened at a part of a device, such as a press of a button.
    pub fn happened(&mut self, device: &str, row: &str, event: &str) -> Result<(), Broken> {
        if !self.has_heard_of(device) {
            return Ok(());
        }
        self.take::<Value>("happened", &json!([device, row, event])).map(drop)
    }

    fn has_heard_of(&self, device: &str) -> bool {
        self.shared.others.borrow().is_none() || self.told.contains(device)
    }

    /// Asks the library for something, or tells it something.
    pub fn take<T: DeserializeOwned>(&mut self, what: &str, given: &Value) -> Result<T, Broken> {
        self.take_json(what, given.to_string())
    }

    fn take_json<T: DeserializeOwned>(&mut self, what: &str, given: String) -> Result<T, Broken> {
        self.begin();
        let answer = self.context.with(|ctx| {
            let ask = || -> rquickjs::Result<String> { self.take.clone().restore(&ctx)?.call((what, given)) };
            ask().catch(&ctx).map_err(|error| Broken(error.to_string()))
        });
        self.settle()?;
        serde_json::from_str(&answer?).map_err(|error| Broken(format!("{what}: {error}")))
    }

    /// When a timer wants something the next time.
    pub fn next_timer(&self) -> Option<Instant> {
        let (mut timers, mut unwanted) = (self.shared.timers.borrow_mut(), self.shared.unwanted.borrow_mut());
        while let Some(Reverse((_, id))) = timers.peek() {
            if !unwanted.remove(id) {
                break;
            }
            timers.pop();
        }
        timers.peek().map(|Reverse((at, _))| *at)
    }

    /// Runs what is due.
    pub fn wake(&mut self, now: Instant) -> Result<(), Broken> {
        while self.next_timer().is_some_and(|at| at <= now) {
            let Some(Reverse((_, id))) = self.shared.timers.borrow_mut().pop() else { break };
            self.take::<Value>("wake", &json!([id]))?;
        }
        Ok(())
    }

    /// Ends all files, so that code in the middle of something can put things in order: in `finally`, with `using` or in the
    /// `dispose` of a device. It can't wait for anything there.
    pub fn stop(&mut self) -> Result<(), Broken> {
        self.take::<Value>("stopFiles", &json!([])).map(drop)
    }

    /// Gone as soon as the engine is gone, with all that the code had.
    #[cfg(test)]
    pub fn is_there(&self) -> std::rc::Weak<impl Sized + use<>> {
        Rc::downgrade(&self.shared)
    }

    /// What the code did since the last time.
    pub fn did(&self) -> Vec<Did> {
        self.shared.did.take()
    }

    fn begin(&self) {
        self.shared.since.set(Instant::now());
        self.shared.worked.set(ThreadTime::now());
        self.shared.orders.set(0);
    }

    /// Runs what waits for something that is there already, and looks whether it can go on.
    fn settle(&self) -> Result<(), Broken> {
        self.context.with(|ctx| {
            while let Err(error) = ctx.drain_jobs() {
                self.shared
                    .unheard
                    .borrow_mut()
                    .push(error.into_value(&ctx).map_or_else(|error| error.to_string(), |value| in_words(&value)));
                if self.shared.is_lost() {
                    break;
                }
            }
        });
        for words in self.shared.unheard.take() {
            self.shared
                .did
                .borrow_mut()
                .push(Did { what: "log".into(), given: vec![Value::Null, "error".into(), words.into()] });
        }
        if self.shared.orders.get() > MOST_ORDERS {
            return Err(Broken(format!("This gave more than {MOST_ORDERS} commands at once, so it was stopped.")));
        }
        if self.shared.is_lost() {
            let seconds = LONGEST_THOUGHT.as_secs();
            return Err(Broken(format!(
                "This computed for more than {seconds} seconds without a break, so it was stopped."
            )));
        }
        Ok(())
    }
}

impl Shared {
    /// Whether the code has to be stopped. Only the time counts in which it really computed, because a busy computer can let
    /// it wait for as long.
    fn is_lost(&self) -> bool {
        let is_late = || self.since.get().elapsed() > LONGEST_THOUGHT;
        self.orders.get() > MOST_ORDERS || (is_late() && self.worked.get().elapsed() > LONGEST_THOUGHT)
    }

    fn call(&self, what: String, given: &str, offset: &dyn Fn(i64) -> i32) -> Option<String> {
        let given: Vec<Value> = serde_json::from_str(given).unwrap_or_default();
        let number = |index: usize| given.get(index).and_then(Value::as_f64).unwrap_or_default();
        match what.as_str() {
            "offset" => return Some(offset(number(0) as i64).to_string()),
            "now" => return Some(self.time.clock().to_string()),
            "all" => return Some(list(self.others.take().unwrap_or_default().values())),
            "wait" => {
                let at = self.time.now() + Duration::from_secs_f64(number(1).clamp(0., 1e10) / 1000.);
                self.timers.borrow_mut().push(Reverse((at, number(0) as u64)));
            }
            "unwait" => {
                self.unwanted.borrow_mut().insert(number(0) as u64);
            }
            _ => {
                self.orders.set(self.orders.get() + usize::from(what == "order"));
                // What comes until the engine notices would only take memory.
                if self.orders.get() <= MOST_ORDERS {
                    self.did.borrow_mut().push(Did { what, given });
                }
            }
        }
        None
    }
}

/// Runs a module and returns what it exports.
fn run<'js>(ctx: &Ctx<'js>, name: &str, code: &str) -> rquickjs::Result<Object<'js>> {
    let (module, done) = Module::declare(ctx.clone(), name, code)?.eval()?;
    match done.result::<rquickjs::Value<'js>>() {
        Some(result) => result.and_then(|_| module.namespace()),
        None => Err(Exception::throw_message(ctx, "A file can't wait for something outside of a function.")),
    }
}

/// The module with all devices that the files use, or the same for rooms and floors. One that isn't there any more is there
/// all the same.
fn names_module<'a>(names: impl Iterator<Item = &'a String>, made_by: &str) -> String {
    let names: BTreeSet<&String> = names.filter(|name| is_name(name)).collect();
    let lines = names.iter().map(|name| format!("export const {name} = {made_by}({name:?});\n"));
    format!("import {{ {made_by} }} from \"inside\";\n{}", lines.collect::<String>())
}

impl Lender {
    pub fn of(file: &RuleFile) -> Self {
        Self { name: file.name.clone(), version: file.version.clone(), exports: file.exports.clone() }
    }

    /// The module that stands for it.
    fn module(&self) -> String {
        let names = self.exports.iter().filter(|name| is_name(name));
        let lines = names.map(|name| format!("export const {name} = borrowed({:?}, {name:?});\n", self.name));
        format!("import {{ borrowed }} from \"inside\";\n{}", lines.collect::<String>())
    }
}

/// Nothing else gets into code from here.
fn is_name(name: &str) -> bool {
    let mut letters = name.chars();
    letters.next().is_some_and(|first| first.is_alphabetic() || first == '_')
        && letters.all(|it| it.is_alphanumeric() || it == '_')
}

fn in_words(value: &rquickjs::Value<'_>) -> String {
    match value.as_exception() {
        Some(exception) => exception.to_string(),
        None => value.as_string().and_then(|text| text.to_string().ok()).unwrap_or_else(|| format!("{value:?}")),
    }
}
