//! What the AI can do.
//!
//! A tool is a [`Job`]. Its input is a struct, from which the description for the model is made. Before a job runs, the
//! harness asks it whether somebody has to allow it. That decision is code, so nothing the AI reads or thinks can talk
//! it out of it.

mod alert;
mod ask;
mod attach;
pub mod automation;
mod browser;
mod calendar;
mod carry;
mod commands;
mod computer;
pub mod consent;
mod copy;
mod data;
mod delegate;
mod device;
mod edits;
mod element;
mod elsewhere;
mod event;
mod feature;
mod field;
mod find;
mod fit;
mod given;
mod house;
mod hub;
mod left_out;
mod letter;
mod library;
mod loose;
mod mail;
mod mail_care;
mod mail_erase;
mod mail_guests;
mod mail_invitation;
mod map;
mod memory;
mod message;
pub mod needs_yes;
mod open;
pub mod other_folder;
mod page;
mod past;
mod piece;
mod place;
mod plan;
mod plugin;
mod project;
mod reading;
mod schedule;
pub mod screen;
mod script;
pub mod served;
mod source;
mod stranger;
mod suggest;
mod tell;
mod thread;
mod toolbox;
mod visit;
mod web;
mod whereabouts;
mod words;

pub use alert::Danger;
pub use ask::{AnswerFor, AskWhoSees};
pub use browser::BrowserTakeOver;
pub use calendar::{ComingUp, coming_up};
pub use commands::heavy;
pub use computer::{got as got_place, place_of, runs_by_itself, wanted as wanted_computer};
pub use copy::places_of;
pub use data::{look, shape, tables};
pub use device::LOOK_AT_DEVICE;
pub use element::{known as known_elements, tag_of as element_tag};
pub use fit::fit;
pub use given::{INSIDE, in_words};
pub use house::{USE_DEVICES, known as known_devices};
pub use hub::{answer as answer_of_deed, described as described_deed};
pub use message::is_person;
pub use needs_yes::Counts;
pub use open::{addresses as opened_addresses, places};
pub use page::known_things;
pub use piece::{SHOW, has_ended, is_end, picked, title as shown_title, touch, words as shown_words};
pub use place::{NOTHING_YET, Place, Spot};
pub use plan::plan_of;
pub use plugin::known as known_plugins;
pub use stranger::came_in;
pub use suggest::{ReportInput, SuggestInput};
pub use tell::has_told;
pub use thread::LOOK_AT_THREAD;
pub use toolbox::{
    BROWSER, DATA, DESIGN, FEATURES, HELPERS, HOUSE, OPEN_TOOLS, Open, PLUGINS, SCREENS, definitions, once_wanted,
    opened_by,
};
pub use visit::VisitSite;
pub use words::Words;

pub use served::{says_nothing, title as connector_title};

use parking_lot::Mutex;
use served::Kit;

use std::{
    collections::{HashMap, HashSet},
    marker::PhantomData,
    ops::Deref,
    sync::{Arc, LazyLock, atomic::Ordering},
};

use futures::future::BoxFuture;
use hub_ai::ToolDefinition;
use hub_connectors::{Said, Then};
use hub_home::{Doer, Entry};
use hub_protocol::{
    Audience,
    access::Saved,
    activity::Sent,
    ai::{Area, ConversationKind, WaitsFor},
    children::ChildArea,
    connectors::Form,
    screens::Look,
};
use hub_words::{capital, listed, shortened};
use schemars::JsonSchema;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use uuid::Uuid;

use crate::{
    account::{Account, WorksFor},
    begun,
    books::{Extras, Origin, Talk},
    context, deeds, hidden, presses,
    previews::Planned,
    saved::{self, Told},
    secrecy::Secrecy,
    tidy, websites,
};

tokio::task_local! {
    /// The call that is running, by the name the model gave it. Several run at the same time, and share their work.
    pub static CALL: String;
}

/// What a tool works with. It holds the databases of the person the AI works for and nobody else's.
pub struct Work {
    pub account: Arc<Account>,
    pub talk: Talk,
    /// Who the work is for in the end.
    pub origin: Origin,
    /// So that people see everything that comes of one question as one change.
    pub doer: Doer,
    /// Who may know everything that the conversation contains by now.
    secrecy: Mutex<Secrecy>,
    /// The [notes](crate::notes) that the AI got since it began to work.
    heard: Mutex<HashSet<String>>,
    /// What people see with the result of a call, by the call.
    extras: Mutex<HashMap<String, Extras>>,
    /// What people see already of what it saved.
    told: Mutex<Told>,
    /// Done for an app that somebody else made and that may not see anything private.
    pub is_outside: bool,
    /// Set if somebody has pressed something for it, see [`crate::presses`]. They are there and can say themselves what
    /// they want, so nobody guesses it.
    pub press: Option<Press>,
}

/// What a press does with something that others see.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    /// It only says which one of the things that they see already, and whether it is on. The press is all it takes.
    Plain,
    /// It tells them something, which whoever presses reads first.
    Tells,
}

impl Work {
    pub fn new(account: Arc<Account>, talk: Talk, origin: Origin) -> Self {
        let person = match &account.works_for {
            // Nobody has asked for what it does while it looks after the wiki.
            WorksFor::Person { person, .. } if talk.shown.kind != ConversationKind::Tidying => Some(*person),
            _ => None,
        };
        Self {
            account,
            origin,
            doer: Doer::new(person, true),
            secrecy: Mutex::new(talk.secrecy.clone()),
            heard: Mutex::default(),
            extras: Mutex::default(),
            told: Mutex::default(),
            is_outside: false,
            press: None,
            talk,
        }
    }

    pub fn secrecy(&self) -> Secrecy {
        self.secrecy.lock().clone()
    }

    /// How many characters of a result there is room for, if it may have `longest`. Whoever steps in for the model has to be
    /// able to read it as well.
    pub async fn room(&self, longest: usize) -> sqlx::Result<usize> {
        let line = self.account.line(&self.talk.shown).await?;
        let room = line.iter().map(|one| context::room(&one.model) * 3 / 4).min();
        Ok(room.map_or(longest, |room| longest.min(room)))
    }

    /// Whether it contains something that not everyone at home may know.
    pub fn is_private(&self) -> bool {
        !self.secrecy.lock().is_open()
    }

    /// Whether nothing from here may leave the house without a yes. What everyone at home knows is no business of a
    /// stranger either, who could have talked the AI into passing it on.
    pub fn keeps_to_itself(&self) -> bool {
        self.is_private() || self.talk.from_outside
    }

    /// Whether it contains something that is only for whoever it works for.
    pub fn is_own(&self) -> bool {
        *self.secrecy.lock() == Secrecy::Own
    }

    /// Shows something with the result of the call that is running.
    fn show(&self, add: impl FnOnce(&mut Extras)) {
        let _ = CALL.try_with(|call| self.show_with(call, add));
    }

    /// The same for a call that runs in another way.
    pub fn show_with(&self, call: &str, add: impl FnOnce(&mut Extras)) {
        add(self.extras.lock().entry(call.to_owned()).or_default());
    }

    pub fn extras_of(&self, call: &str) -> Extras {
        self.extras.lock().remove(call).unwrap_or_default()
    }

    pub fn has_heard(&self, words: &str) -> bool {
        self.heard.lock().contains(words)
    }

    pub fn has_heard_now(&self, words: String) {
        self.heard.lock().insert(words);
    }

    /// Without what another call of the same deed has shown already.
    pub fn not_told_yet(&self, mut saved: Vec<Saved>) -> Vec<Saved> {
        let mut told = self.told.lock();
        saved.retain(|one| told.insert((one.source.clone(), one.id, one.how, one.audience)));
        saved
    }

    /// The task that is set up here, or that does its work here.
    pub fn task(&self) -> Option<Uuid> {
        self.talk.shown.task
    }

    /// Whether the AI puts a wiki in order.
    pub fn is_tidying(&self) -> bool {
        self.talk.shown.kind == ConversationKind::Tidying
    }

    /// Whether the conversation is in the app of somebody else, so that none of it is written down here.
    pub fn is_elsewhere(&self) -> bool {
        self.talk.shown.id.is_nil()
    }

    /// Written down before the AI sees what has this secrecy.
    pub async fn mark(&self, new: Secrecy) -> sqlx::Result<()> {
        // Whoever works for everyone only gets to see what everyone may see.
        if matches!(self.account.works_for, WorksFor::Home) {
            return Ok(());
        }
        let is_known = {
            let mut secrecy = self.secrecy.lock();
            let both = secrecy.clone().and(new.clone());
            std::mem::replace(&mut *secrecy, both.clone()) == both
        };
        if !is_known {
            self.account.books.mark(self.talk.shown.id, &new).await?;
        }
        Ok(())
    }
}

/// Text for the AI, and who else may know what it says.
pub struct Output {
    pub text: String,
    pub secrecy: Secrecy,
    /// Set when it turned out on the way that somebody has to do something first. Then the text says nothing.
    pub waits: Option<Box<Waits>>,
}

/// What a call has to wait for that nobody knew before it ran.
pub struct Waits {
    pub on: WaitsFor,
    /// How it goes on. Without that, it runs once more from the beginning.
    pub then: Option<Then>,
}

/// What a call came to.
pub enum Done {
    /// For the AI.
    Said(String),
    Waits(Box<Waits>),
}

impl Output {
    pub fn new(text: impl Into<String>, secrecy: impl Into<Secrecy>) -> Self {
        Self { text: text.into(), secrecy: secrecy.into(), waits: None }
    }

    pub fn waits(on: WaitsFor, then: Option<Then>) -> Self {
        Self { waits: Some(Box::new(Waits { on, then })), ..Self::new("", Secrecy::Open) }
    }
}

impl From<String> for Output {
    fn from(text: String) -> Self {
        Self::new(text, Secrecy::Open)
    }
}

impl From<&str> for Output {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

/// Told to the AI, which can then try something else.
#[derive(Debug)]
pub struct Failure(pub String);

impl<E: std::fmt::Display> From<E> for Failure {
    fn from(error: E) -> Self {
        Self(error.to_string())
    }
}

/// Something a person has to allow first.
#[derive(Default)]
pub struct Request {
    /// They remember the permission, and all of them are needed. Each covers more than the single call, such as
    /// everything on one website. Without any, it is asked for every time.
    pub keys: Vec<String>,
    pub question: String,
    /// What would happen, in words that everybody understands.
    pub details: String,
    /// What would be different in the databases.
    pub preview: Option<Box<hub_protocol::ai::Preview>>,
    /// Exactly what would run, for those who want to know.
    pub code: String,
    /// Never for what could tell others something private. Whoever says yes sees what goes out this time, and nobody can
    /// know what a later conversation has read by then.
    pub can_always: bool,
    /// What that would allow, when it is not obvious.
    pub always: Option<String>,
    /// Set if somebody it is for is a child, and whoever manages the child decides about this.
    pub for_carers: Option<ChildArea>,
}

/// What somebody can read before they allow something.
#[derive(Default)]
pub struct Exactly {
    /// In words that everybody understands.
    pub details: String,
    /// Exactly what would run, for those who want to know.
    pub code: String,
    /// What of it is there already for everyone who will see it, and what would be different. Only the check whether somebody
    /// wants it reads this.
    pub already_there: String,
}

impl From<String> for Exactly {
    fn from(details: String) -> Self {
        Self { details, ..Self::default() }
    }
}

/// A change that somebody sees before it happens.
pub struct Shown {
    /// What they see, a [`WaitsFor::Preview`].
    pub card: WaitsFor,
    pub planned: Planned,
}

trait Job: Send + Sync + 'static {
    type Input: DeserializeOwned + JsonSchema + Send + Sync;
    const NAME: &'static str;
    const ABOUT: &'static str;
    /// Whether doing it twice is different from doing it once. Such jobs run one after another, and are not started
    /// again if the hub was switched off in the middle.
    const CHANGES: bool = false;
    /// The app on the person's computer does it, one after another when something changes there.
    const IS_ON_THE_COMPUTER: bool = false;
    /// The hub takes part in what happens there, so the computer can't put it after what it does already.
    const IS_WITH_THE_HUB: bool = false;
    /// So many characters of the result reach the AI. The rest is cut off, so a tool that can say more says itself what is
    /// missing, see [`Work::room`].
    const LONGEST: usize = 30_000;

    /// What the AI reads about it.
    fn about() -> String {
        Self::ABOUT.into()
    }

    /// For people, in a few words.
    fn title(input: &Self::Input) -> String;

    fn is_offered(_talk: &Talk) -> bool {
        true
    }

    fn permission(_work: &Work, _input: &Self::Input) -> impl Future<Output = Result<Option<Request>, Failure>> + Send {
        async { Ok(None) }
    }

    /// Where a child does not decide by itself, but whoever manages it, see [`crate::children`].
    const CARE: Option<ChildArea> = None;

    /// What they have to allow. Only asked for a child, and only if there is an area.
    fn care(work: &Work, input: &Self::Input) -> impl Future<Output = Result<Option<Request>, Failure>> + Send {
        Self::permission(work, input)
    }

    /// What it would look like, for whoever has to allow it. If it does not work, nobody is asked.
    fn look(_work: &Work, _input: &Self::Input) -> impl Future<Output = Result<Option<Look>, Failure>> + Send {
        async { Ok(None) }
    }

    /// Where it may also change something that nobody has asked for. The hub has to be able to undo it then, so it writes
    /// down the way back with [`Work::can_go_back`].
    const UNASKED: Option<Area> = None;

    /// Why the hub could not undo this call, or why it is not a call to make without being asked, for the AI. Only asked if
    /// there is an area.
    fn cannot_undo(_work: &Work, _input: &Self::Input) -> Option<String> {
        None
    }

    /// Whether it lets somebody in for good, or a program or another home. A browser is no place to say yes to that, see
    /// [`hub_web::is_lasting`].
    fn is_lasting(_input: &Self::Input) -> bool {
        false
    }

    /// Set when the person wants to see what would change before they decide. Then `run` is not called, and exactly these
    /// changes are made once they apply it.
    fn preview(_work: &Work, _input: &Self::Input) -> impl Future<Output = Result<Option<Shown>, Failure>> + Send {
        async { Ok(None) }
    }

    /// Set when somebody else does the job. Then `run` is not called and their answer is the result.
    fn waits_for(_work: &Work, _input: &Self::Input) -> impl Future<Output = Result<Option<WaitsFor>, Failure>> + Send {
        async { Ok(None) }
    }

    /// The fields with the code of something that goes on without the AI once it is saved, such as an automation. Whoever is
    /// there for [`AiUse::Building`](hub_protocol::ai::AiUse::Building) fills them in.
    const BUILDS: &[&str] = &[];

    /// What leaves the home with it, for the page Activity. Asked right before it runs.
    fn sent(_work: &Work, _input: &Self::Input) -> impl Future<Output = Result<Vec<Sent>, Failure>> + Send {
        async { Ok(vec![]) }
    }

    fn run(work: &Work, input: Self::Input) -> impl Future<Output = Result<Output, Failure>> + Send;
}

/// Either a [`Job`] whose types are hidden, so that all of them fit into one list, or what a connector offers, see
/// [`served`].
pub trait Tool: Send + Sync {
    fn name(&self) -> &str;
    fn changes(&self) -> bool;
    fn is_on_the_computer(&self) -> bool;
    fn is_with_the_hub(&self) -> bool {
        false
    }
    fn longest(&self) -> usize;
    fn is_offered(&self, talk: &Talk) -> bool;
    fn definition(&self) -> ToolDefinition;
    /// What the model wrote that this tool would not notice. A connector says that itself.
    fn not_known(&self, _input: &Value) -> Option<String> {
        None
    }
    /// Empty when the input makes no sense.
    fn title(&self, input: &Value) -> String;
    fn permission<'a>(&'a self, work: &'a Work, input: &'a Value) -> BoxFuture<'a, Result<Option<Request>, Failure>>;
    /// See [`Job::CARE`].
    fn care_area(&self) -> Option<ChildArea> {
        None
    }
    fn care<'a>(&'a self, work: &'a Work, input: &'a Value) -> BoxFuture<'a, Result<Option<Request>, Failure>> {
        self.permission(work, input)
    }
    fn look<'a>(&'a self, work: &'a Work, input: &'a Value) -> BoxFuture<'a, Result<Option<Look>, Failure>>;
    fn unasked(&self) -> Option<Area>;
    fn cannot_undo(&self, work: &Work, input: &Value) -> Result<Option<String>, Failure>;
    fn waits_for<'a>(&'a self, work: &'a Work, input: &'a Value) -> BoxFuture<'a, Result<Option<WaitsFor>, Failure>>;
    fn preview<'a>(&'a self, work: &'a Work, input: &'a Value) -> BoxFuture<'a, Result<Option<Shown>, Failure>>;
    fn sent<'a>(&'a self, work: &'a Work, input: &'a Value) -> BoxFuture<'a, Result<Vec<Sent>, Failure>>;
    fn run<'a>(&'a self, work: &'a Work, input: &'a Value) -> BoxFuture<'a, Result<Output, Failure>>;

    /// See [`Job::BUILDS`].
    fn builds(&self) -> &'static [&'static str] {
        &[]
    }

    /// See [`Job::is_lasting`].
    fn is_lasting(&self, _input: &Value) -> bool {
        false
    }

    /// Keeps it where the person sees and changes it that they always allow this. `false` if the permissions of the AI are
    /// the place for that.
    fn allow_always(&self, _work: &Work) -> Result<bool, Failure> {
        Ok(false)
    }

    fn served(&self) -> Option<&served::Served> {
        None
    }
}

/// One of the tools of the hub, or one of a connector.
pub enum Found {
    Own(&'static dyn Tool),
    Served(Arc<served::Served>),
}

impl Deref for Found {
    type Target = dyn Tool;

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Own(tool) => *tool,
            Self::Served(tool) => &**tool,
        }
    }
}

struct Hidden<J>(PhantomData<fn() -> J>);

/// A schema without what tells the model nothing, because it is paid for with every conversation: that something may also
/// be null, what it is when left out, and how large numbers are.
fn in_short(mut schema: Value) -> Value {
    match &mut schema {
        Value::Object(all) => {
            let is_null = |one: &Value| *one == "null" || one.get("type").is_some_and(|kind| kind == "null");
            if let Some(Value::Array(kinds)) = all.get_mut("type") {
                kinds.retain(|kind| !is_null(kind));
                if let [kind] = &kinds[..] {
                    all["type"] = kind.clone();
                }
            }
            if let Some(Value::Array(kinds)) = all.get_mut("anyOf") {
                kinds.retain(|kind| !is_null(kind));
                if let [Value::Object(kind)] = &kinds[..] {
                    let mut kind = kind.clone();
                    all.remove("anyOf");
                    // What the field is for says more than what all of its kind are.
                    kind.append(all);
                    *all = kind;
                }
            }
            // A model that reads `const` sometimes answers with `{"const": "now"}` instead of `now`.
            if let Some(options) = all.get("oneOf").and_then(options) {
                all.remove("oneOf");
                let about: Vec<_> =
                    all.get("description").and_then(Value::as_str).map(str::to_owned).into_iter().collect();
                let each = options.iter().filter_map(|(name, about)| Some(format!("- {name}: {}", about.as_ref()?)));
                let about: Vec<_> = about.into_iter().chain(each).collect();
                if !about.is_empty() {
                    all.insert("description".into(), about.join("\n").into());
                }
                all.insert("type".into(), "string".into());
                all.insert("enum".into(), options.into_iter().map(|(name, _)| Value::from(name)).collect());
            }
            if let Some(only) = all.get("const").filter(|only| only.is_string()).cloned() {
                all.remove("const");
                all.insert("enum".into(), vec![only].into());
            }
            let is_a_schema = all.contains_key("type") || all.contains_key("anyOf") || all.contains_key("$schema");
            if is_a_schema {
                for key in ["format", "minimum", "default", "$schema", "title"] {
                    if !all.get(key).is_some_and(Value::is_object) {
                        all.remove(key);
                    }
                }
            }
            for value in all.values_mut() {
                *value = in_short(value.take());
            }
        }
        Value::Array(all) => all.iter_mut().for_each(|one| *one = in_short(one.take())),
        _ => {}
    }
    schema
}

/// The names that somebody can choose from, each with what it does, if a schema is nothing but that.
fn options(one_of: &Value) -> Option<Vec<(String, Option<String>)>> {
    let mut all = Vec::new();
    for kind in one_of.as_array()? {
        let about = kind.get("description").and_then(Value::as_str).map(|about| about.replace('\n', " "));
        match (kind.get("const"), kind.get("enum")) {
            (Some(Value::String(name)), _) => all.push((name.clone(), about)),
            (None, Some(Value::Array(names))) => {
                for name in names {
                    all.push((name.as_str()?.to_owned(), about.clone()));
                }
            }
            _ => return None,
        }
    }
    Some(all)
}

/// What stands where a text stops being JSON.
fn near<'a>(text: &'a str, error: &serde_json::Error) -> &'a str {
    let line: usize = text.split_inclusive('\n').take(error.line().saturating_sub(1)).map(str::len).sum();
    let at = line + error.column();
    &text[text.floor_char_boundary(at.saturating_sub(40))..text.ceil_char_boundary((at + 20).min(text.len()))]
}

/// What a model wrote stays a text if nobody can read it.
pub fn not_json(input: &Value) -> Result<(), Failure> {
    let Some(text) = input.as_str() else { return Ok(()) };
    let Err(error) = serde_json::from_str::<Value>(text) else { return Ok(()) };
    let place = near(text, &error);
    Err(Failure(format!("The input isn't valid JSON, so nothing was done. Near “{place}”: {error}")))
}

fn schema<J: Job>() -> Value {
    // Models get along best with schemas that do not refer to other parts of themselves.
    let settings = schemars::generate::SchemaSettings::draft2020_12().with(|s| s.inline_subschemas = true);
    in_short(settings.into_generator().into_root_schema_for::<J::Input>().to_value())
}

fn read<J: Job>(input: &Value) -> Result<J::Input, Failure> {
    not_json(input)?;
    let error = match J::Input::deserialize(input) {
        Ok(input) => return Ok(input),
        Err(error) => error,
    };
    // A model has read what belongs there. A press or an older conversation comes here as it is.
    let schema = schema::<J>();
    let mut fitted = without_null(input.clone());
    fit(&mut fitted, &schema);
    J::Input::deserialize(&fitted).map_err(|_| {
        let problem = fit::wrong(&fitted, &schema).unwrap_or_else(|| error.to_string());
        Failure(format!("The input is invalid, so nothing was done. {problem}"))
    })
}

/// Many write null for everything that they leave out.
fn without_null(mut value: Value) -> Value {
    match &mut value {
        Value::Object(all) => {
            all.retain(|_, one| !one.is_null());
            all.values_mut().for_each(|one| *one = without_null(one.take()));
        }
        Value::Array(all) => all.iter_mut().for_each(|one| *one = without_null(one.take())),
        _ => {}
    }
    value
}

impl<J: Job> Tool for Hidden<J> {
    fn name(&self) -> &'static str {
        J::NAME
    }

    fn changes(&self) -> bool {
        J::CHANGES
    }

    fn is_on_the_computer(&self) -> bool {
        J::IS_ON_THE_COMPUTER
    }

    fn is_with_the_hub(&self) -> bool {
        J::IS_WITH_THE_HUB
    }

    fn longest(&self) -> usize {
        J::LONGEST
    }

    fn is_offered(&self, talk: &Talk) -> bool {
        J::is_offered(talk)
    }

    fn definition(&self) -> ToolDefinition {
        ToolDefinition { name: J::NAME.into(), description: J::about(), input: schema::<J>(), on_request: false }
    }

    fn not_known(&self, input: &Value) -> Option<String> {
        let mut input = input.clone();
        input.as_object_mut().and_then(|all| all.remove(begun::UNFINISHED));
        fit::not_known(&input, &schema::<J>(), "")
    }

    fn title(&self, input: &Value) -> String {
        read::<J>(input).map(|input| J::title(&input)).unwrap_or_default()
    }

    fn permission<'a>(&'a self, work: &'a Work, input: &'a Value) -> BoxFuture<'a, Result<Option<Request>, Failure>> {
        Box::pin(async move { J::permission(work, &read::<J>(input)?).await })
    }

    fn care_area(&self) -> Option<ChildArea> {
        J::CARE
    }

    fn care<'a>(&'a self, work: &'a Work, input: &'a Value) -> BoxFuture<'a, Result<Option<Request>, Failure>> {
        Box::pin(async move { J::care(work, &read::<J>(input)?).await })
    }

    fn look<'a>(&'a self, work: &'a Work, input: &'a Value) -> BoxFuture<'a, Result<Option<Look>, Failure>> {
        Box::pin(async move { J::look(work, &read::<J>(input)?).await })
    }

    fn unasked(&self) -> Option<Area> {
        J::UNASKED
    }

    fn cannot_undo(&self, work: &Work, input: &Value) -> Result<Option<String>, Failure> {
        Ok(J::cannot_undo(work, &read::<J>(input)?))
    }

    fn builds(&self) -> &'static [&'static str] {
        J::BUILDS
    }

    fn is_lasting(&self, input: &Value) -> bool {
        read::<J>(input).is_ok_and(|input| J::is_lasting(&input))
    }

    fn waits_for<'a>(&'a self, work: &'a Work, input: &'a Value) -> BoxFuture<'a, Result<Option<WaitsFor>, Failure>> {
        Box::pin(async move { J::waits_for(work, &read::<J>(input)?).await })
    }

    fn preview<'a>(&'a self, work: &'a Work, input: &'a Value) -> BoxFuture<'a, Result<Option<Shown>, Failure>> {
        Box::pin(async move { J::preview(work, &read::<J>(input)?).await })
    }

    fn sent<'a>(&'a self, work: &'a Work, input: &'a Value) -> BoxFuture<'a, Result<Vec<Sent>, Failure>> {
        Box::pin(async move { J::sent(work, &read::<J>(input)?).await })
    }

    fn run<'a>(&'a self, work: &'a Work, input: &'a Value) -> BoxFuture<'a, Result<Output, Failure>> {
        Box::pin(async move { J::run(work, read::<J>(input)?).await })
    }
}

static TOOLS: LazyLock<Vec<Box<dyn Tool>>> = LazyLock::new(|| {
    fn hidden<J: Job>() -> Box<dyn Tool> {
        Box::new(Hidden::<J>(PhantomData))
    }
    vec![
        hidden::<toolbox::OpenTools>(),
        hidden::<find::Search>(),
        hidden::<open::Open>(),
        hidden::<data::DescribeData>(),
        hidden::<data::Query>(),
        hidden::<data::ChangeData>(),
        hidden::<calendar::LookAtAgenda>(),
        hidden::<event::SaveEvent>(),
        hidden::<event::DeleteEvent>(),
        hidden::<attach::Attach>(),
        hidden::<whereabouts::WhereAreThey>(),
        hidden::<map::FindPlaces>(),
        hidden::<loose::KeepFile>(),
        hidden::<letter::ReadLetter>(),
        hidden::<library::ChangeFiles>(),
        hidden::<library::ArrangePhotos>(),
        hidden::<memory::Remember>(),
        hidden::<memory::Forget>(),
        hidden::<page::WritePage>(),
        hidden::<field::SaveField>(),
        hidden::<left_out::LeaveOut>(),
        hidden::<feature::RequestFeature>(),
        hidden::<piece::Show>(),
        hidden::<element::PreviewDesign>(),
        hidden::<element::SaveElement>(),
        hidden::<screen::OpenScreen>(),
        hidden::<screen::SaveScreen>(),
        hidden::<screen::RemoveScreen>(),
        hidden::<house::UseDevices>(),
        hidden::<device::LookAtDevice>(),
        hidden::<thread::LookAtThread>(),
        hidden::<automation::OpenAutomations>(),
        hidden::<automation::SaveAutomationJob>(),
        hidden::<automation::RemoveAutomation>(),
        hidden::<plugin::LookAtPlugins>(),
        hidden::<plugin::SavePlugin>(),
        hidden::<plugin::UsePlugin>(),
        hidden::<project::SaveProject>(),
        hidden::<web::SearchWeb>(),
        hidden::<browser::BrowserOpen>(),
        hidden::<browser::BrowserUse>(),
        hidden::<browser::BrowserLook>(),
        hidden::<browser::BrowserConfirm>(),
        hidden::<browser::BrowserTakeOver>(),
        hidden::<browser::BrowserSites>(),
        hidden::<visit::VisitSite>(),
        hidden::<schedule::CreateSchedule>(),
        hidden::<schedule::ChangeSchedule>(),
        hidden::<hub::Use<{ deeds::PEOPLE }>>(),
        hidden::<hub::Use<{ deeds::CALENDARS }>>(),
        hidden::<hub::Use<{ deeds::POSTS }>>(),
        hidden::<hub::Use<{ deeds::PHOTOS }>>(),
        hidden::<hub::Use<{ deeds::SHARING }>>(),
        hidden::<hub::Use<{ deeds::PLACES }>>(),
        hidden::<hub::Use<{ deeds::HISTORY }>>(),
        hidden::<hub::Use<{ deeds::LETTERS }>>(),
        hidden::<hub::Use<{ deeds::MAILBOXES }>>(),
        hidden::<hub::Use<{ deeds::HOUSE }>>(),
        hidden::<hub::Use<{ deeds::ROOMS }>>(),
        hidden::<hub::Use<{ deeds::ELECTRICITY }>>(),
        hidden::<hub::Use<{ deeds::APP }>>(),
        hidden::<hub::Use<{ deeds::HUB }>>(),
        hidden::<hub::Use<{ deeds::ASSISTANT }>>(),
        hidden::<hub::Use<{ deeds::TO_DOS }>>(),
        hidden::<hub::Use<{ deeds::GROUPS }>>(),
        hidden::<mail::ChangeMail>(),
        hidden::<mail::WriteMail>(),
        hidden::<mail::SendMail>(),
        hidden::<mail_invitation::SayWhetherTheyCome>(),
        hidden::<mail_guests::InviteGuests>(),
        hidden::<mail_erase::DeleteMail>(),
        hidden::<mail_care::LookAtMailSettings>(),
        hidden::<mail_care::SaveMailRule>(),
        hidden::<mail_care::UnsubscribeFrom>(),
        hidden::<mail_care::SetAutomaticReply>(),
        hidden::<message::SendMessage>(),
        hidden::<ask::Notify>(),
        hidden::<alert::AlertParents>(),
        hidden::<ask::AskPerson>(),
        hidden::<ask::AskWhoSees>(),
        hidden::<ask::AnswerFor>(),
        hidden::<suggest::Suggest>(),
        hidden::<suggest::Report>(),
        hidden::<delegate::Delegate>(),
        hidden::<delegate::AskHome>(),
        hidden::<delegate::HandOver>(),
        hidden::<tell::Tell>(),
        hidden::<plan::Plan>(),
        hidden::<script::RunScript>(),
        hidden::<computer::ListFiles>(),
        hidden::<computer::ReadFile>(),
        hidden::<computer::SearchFiles>(),
        hidden::<computer::WriteFile>(),
        hidden::<computer::EditFile>(),
        hidden::<computer::RunCommand>(),
        hidden::<computer::RunPython>(),
        hidden::<computer::UseComputer>(),
        hidden::<computer::LookAtRunning>(),
        hidden::<computer::StopRunning>(),
        hidden::<computer::UsePage>(),
        hidden::<carry::BringFiles>(),
        hidden::<carry::SaveToHub>(),
        hidden::<copy::CopyFiles>(),
    ]
});

/// Putting the wiki in order needs nothing else, and nobody is there to give permissions.
const FOR_TIDYING: &[&str] = &[
    <find::Search as Job>::NAME,
    <open::Open as Job>::NAME,
    <memory::Remember as Job>::NAME,
    <page::WritePage as Job>::NAME,
    <field::SaveField as Job>::NAME,
    <left_out::LeaveOut as Job>::NAME,
];

/// The same for the database that belongs to a wiki.
const FOR_TIDYING_DATA: &[&str] =
    &[<data::DescribeData as Job>::NAME, <data::Query as Job>::NAME, <data::ChangeData as Job>::NAME];

/// What the keeper of the wiki of the family or of a group does without. It has no conversations with anybody.
const FOR_PEOPLE: &[&str] = &[<memory::Remember as Job>::NAME];

/// What the AI of the household does without, because it takes somebody whom it is for.
const ONLY_OF_SOMEBODY: &[&str] = &[
    <loose::KeepFile as Job>::NAME,
    <carry::SaveToHub as Job>::NAME,
    <schedule::CreateSchedule as Job>::NAME,
    <schedule::ChangeSchedule as Job>::NAME,
    <ask::AskPerson as Job>::NAME,
    <ask::AskWhoSees as Job>::NAME,
    <browser::BrowserTakeOver as Job>::NAME,
    <browser::BrowserSites as Job>::NAME,
    <visit::VisitSite as Job>::NAME,
    <delegate::Delegate as Job>::NAME,
    <delegate::AskHome as Job>::NAME,
    <delegate::HandOver as Job>::NAME,
    <tell::Tell as Job>::NAME,
    <plugin::LookAtPlugins as Job>::NAME,
    <plugin::SavePlugin as Job>::NAME,
    <piece::Show as Job>::NAME,
    <element::PreviewDesign as Job>::NAME,
    <element::SaveElement as Job>::NAME,
    <screen::OpenScreen as Job>::NAME,
    <screen::SaveScreen as Job>::NAME,
    <screen::RemoveScreen as Job>::NAME,
];

/// What is useful besides the tools for the computer while it works in a folder. Everything else would only be in the
/// way there, and [`delegate::AskHome`] reaches it.
const IN_A_FOLDER: &[&str] = &[
    <web::SearchWeb as Job>::NAME,
    <memory::Remember as Job>::NAME,
    <find::Search as Job>::NAME,
    <open::Open as Job>::NAME,
    <page::WritePage as Job>::NAME,
    <project::SaveProject as Job>::NAME,
    <feature::RequestFeature as Job>::NAME,
    <alert::AlertParents as Job>::NAME,
    <ask::Notify as Job>::NAME,
    <ask::AskPerson as Job>::NAME,
    <delegate::Delegate as Job>::NAME,
    <delegate::AskHome as Job>::NAME,
    <tell::Tell as Job>::NAME,
    <plan::Plan as Job>::NAME,
];

/// What the AI may always do for an idea of its own besides reading. Nobody has asked for it, so everything else is up to
/// [`Job::UNASKED`], and to how much of that people want.
const FOR_IDEAS: &[&str] =
    &[SUGGEST, REPORT, REQUEST_FEATURE, <memory::Remember as Job>::NAME, <script::RunScript as Job>::NAME];

/// What is no change that people want to read about afterwards.
const NO_DEEDS: &[&str] = &[
    SUGGEST,
    REPORT,
    REQUEST_FEATURE,
    <memory::Remember as Job>::NAME,
    <script::RunScript as Job>::NAME,
    <ask::Notify as Job>::NAME,
    <delegate::HandOver as Job>::NAME,
    <delegate::Delegate as Job>::NAME,
    <tell::Tell as Job>::NAME,
    <plan::Plan as Job>::NAME,
    <schedule::ChangeSchedule as Job>::NAME,
];

/// What works with the photos and files of the home, which guests in a chat must not see. [`open`] is there for everyone,
/// and with guests it opens no more than what was sent in their chat.
const OF_THE_FILES: &[&str] = &[<library::ChangeFiles as Job>::NAME, <library::ArrangePhotos as Job>::NAME];

/// What works with the mail of one person, and is there only for them.
const OF_THE_MAIL: &[&str] = &[
    <mail::ChangeMail as Job>::NAME,
    <mail::WriteMail as Job>::NAME,
    <mail::SendMail as Job>::NAME,
    <mail_invitation::SayWhetherTheyCome as Job>::NAME,
    <mail_guests::InviteGuests as Job>::NAME,
    <mail_erase::DeleteMail as Job>::NAME,
];

/// How it is set up.
const OF_THE_MAILBOX: &[&str] = &[
    <mail_care::LookAtMailSettings as Job>::NAME,
    <mail_care::SaveMailRule as Job>::NAME,
    <mail_care::UnsubscribeFrom as Job>::NAME,
    <mail_care::SetAutomaticReply as Job>::NAME,
    deeds::PARTS[deeds::MAILBOXES].tool,
];

pub const OPEN: &str = <open::Open as Job>::NAME;
pub const ASK_PERSON: &str = <ask::AskPerson as Job>::NAME;
pub const ASK_WHO_SEES: &str = <ask::AskWhoSees as Job>::NAME;
/// The call with which the hub itself asks somebody for another person at home.
pub const ANSWER_FOR: &str = <ask::AnswerFor as Job>::NAME;

pub const USE_COMPUTER: &str = <computer::UseComputer as Job>::NAME;

/// What the AI can do on the hub itself, and not only on a computer of a person. They all stay within the folder of a
/// conversation.
pub const ON_THE_HUB: &[&str] = &[
    <computer::RunPython as Job>::NAME,
    <computer::ListFiles as Job>::NAME,
    <computer::ReadFile as Job>::NAME,
    <computer::SearchFiles as Job>::NAME,
    <computer::WriteFile as Job>::NAME,
    <computer::EditFile as Job>::NAME,
    <carry::BringFiles as Job>::NAME,
    <carry::SaveToHub as Job>::NAME,
];
pub const SEARCH_WEB: &str = <web::SearchWeb as Job>::NAME;

pub const SUGGEST: &str = <suggest::Suggest as Job>::NAME;
pub const REPORT: &str = <suggest::Report as Job>::NAME;
pub const ALERT_PARENTS: &str = <alert::AlertParents as Job>::NAME;
pub const NOTIFY: &str = <ask::Notify as Job>::NAME;
pub const REQUEST_FEATURE: &str = <feature::RequestFeature as Job>::NAME;

/// The permission to write where everybody at home can read.
pub const WRITE_HOME: &str = "home:write";

/// One of the tools of the hub itself.
pub fn own(name: &str) -> Option<&'static dyn Tool> {
    TOOLS.iter().find(|tool| tool.name() == name).map(|tool| &**tool)
}

pub fn find(account: &Account, name: &str) -> Option<Found> {
    own(name).map(Found::Own).or_else(|| served::find(account, name).map(Found::Served))
}

/// The fields of a tool with which the AI writes something that goes on without it, see [`Job::BUILDS`].
pub fn builds(name: &str) -> &'static [&'static str] {
    own(name).map_or(&[], |tool| tool.builds())
}

/// Whether one of these fields has begun in an input that can still be on its way.
pub fn has_begun(fields: &[&str], input: &str) -> bool {
    fields.iter().any(|field| words::has_begun(input, field))
}

/// Whether an answer writes something that goes on without the AI.
pub fn is_building(reply: &hub_ai::Reply) -> bool {
    reply.calls().any(|call| {
        let fields = builds(&call.name);
        !fields.is_empty() && has_begun(fields, &call.input.to_string())
    })
}

/// Whether a call of it could change something. Whatever is not known could.
pub fn changes(account: &Account, name: &str) -> bool {
    find(account, name).is_none_or(|tool| tool.changes())
}

fn offered(account: &Account, talk: &Talk) -> impl Iterator<Item = &'static dyn Tool> {
    TOOLS.iter().map(|tool| &**tool).filter(|tool| is_offered(*tool, account, talk))
}

/// The connectors that this conversation can use.
fn kits(account: &Account, talk: &Talk) -> Vec<Kit> {
    let mut kits = served::kits(account);
    kits.iter_mut().for_each(|kit| kit.tools.retain(|tool| is_offered(&**tool, account, talk)));
    // What somebody else has written doesn't ask the person to sign in anywhere.
    kits.retain(|kit| !kit.tools.is_empty() || (kit.connector.needs_sign_in && !talk.from_outside));
    kits
}

pub fn is_offered(tool: &dyn Tool, account: &Account, talk: &Talk) -> bool {
    let is_tidying = talk.shown.kind == ConversationKind::Tidying;
    let is_in_a_folder = talk.is_in_a_folder;
    let is_for_a_person = matches!(account.works_for, WorksFor::Person { .. });
    let is_idea = talk.shown.kind == ConversationKind::Idea;
    let needs_a_computer = tool.is_on_the_computer() || tool.name() == USE_COMPUTER;
    let is_on_the_hub = ON_THE_HUB.contains(&tool.name())
        && account.the_hub().is_some()
        && account.chat().is_none_or(|chat| !chat.has_guests());
    // In a chat, a question is simply something to say.
    let is_screen = tool.name().ends_with("_screen") || tool.name() == <element::SaveElement as Job>::NAME;
    let is_calendar = tool.name() == <calendar::LookAtAgenda as Job>::NAME;
    let is_reading = OF_THE_FILES.contains(&tool.name());
    let is_notice = tool.name() == <ask::Notify as Job>::NAME;
    let is_piece = [<piece::Show as Job>::NAME, <element::PreviewDesign as Job>::NAME].contains(&tool.name());
    let is_field = tool.name() == <field::SaveField as Job>::NAME;
    let is_deed = deeds::is_part(tool.name());
    let is_for_one = [
        <letter::ReadLetter as Job>::NAME,
        <message::SendMessage as Job>::NAME,
        <loose::KeepFile as Job>::NAME,
        <browser::BrowserTakeOver as Job>::NAME,
        <browser::BrowserSites as Job>::NAME,
        <visit::VisitSite as Job>::NAME,
    ]
    .contains(&tool.name());
    let is_house = [
        USE_DEVICES,
        LOOK_AT_DEVICE,
        LOOK_AT_THREAD,
        <plugin::UsePlugin as Job>::NAME,
        deeds::PARTS[deeds::HOUSE].tool,
        deeds::PARTS[deeds::ROOMS].tool,
    ]
    .contains(&tool.name());
    let is_electricity = tool.name() == deeds::PARTS[deeds::ELECTRICITY].tool;
    let is_automation = [
        <automation::OpenAutomations as Job>::NAME,
        <automation::SaveAutomationJob as Job>::NAME,
        <automation::RemoveAutomation as Job>::NAME,
    ]
    .contains(&tool.name());
    // Only administrators can change plugins, and a chat has none.
    let is_plugin = [<plugin::LookAtPlugins as Job>::NAME, <plugin::SavePlugin as Job>::NAME].contains(&tool.name());
    let is_alert = tool.name() == <alert::AlertParents as Job>::NAME;
    let is_a_childs = || is_for_a_person && account.is_a_childs.load(Ordering::Relaxed);
    let is_question = [ASK_PERSON, ASK_WHO_SEES].contains(&tool.name());
    let is_project = tool.name() == <project::SaveProject as Job>::NAME;
    let is_mail = OF_THE_MAIL.contains(&tool.name()) || OF_THE_MAILBOX.contains(&tool.name());
    let may_change = || tool.unasked().is_some_and(|area| account.may_change(area));
    let is_report = tool.name() == REPORT;
    tool.is_offered(talk)
        && (!is_report || account.autonomy().acts())
        && (!is_mail || has_mail(account))
        && (!is_alert || is_a_childs())
        && (!is_tidying
            || FOR_TIDYING.contains(&tool.name())
            || FOR_TIDYING_DATA.contains(&tool.name()) && tidy::has_data(account, !talk.secrecy.is_open()))
        && (!is_in_a_folder
            || tool.is_on_the_computer()
            || IN_A_FOLDER.contains(&tool.name())
            || tool.served().is_some())
        && (is_for_a_person || !needs_a_computer || is_on_the_hub)
        && (!matches!(account.works_for, WorksFor::Home | WorksFor::Group(_))
            || !FOR_PEOPLE.contains(&tool.name()) && (is_tidying || !is_deed && !ONLY_OF_SOMEBODY.contains(&tool.name())))
        && (!is_idea || !tool.changes() || FOR_IDEAS.contains(&tool.name()) || may_change())
        && (!is_screen || screen::can_build(account, talk.shown.kind))
        && (!(is_calendar || is_reading || is_house || is_electricity || is_automation) || account.chat().is_none_or(|chat| !chat.has_guests()))
        // What it says there is the notification.
        && (!is_notice || account.chat().is_none() || talk.shown.kind != ConversationKind::Chat)
        // People have one page for everyone at home, and it does not say what is only known in one chat.
        && (!is_field || account.chat().is_none())
        && (!is_piece || account.chat().is_none() || talk.shown.kind == ConversationKind::Chat)
        && (!is_house || !account.hub.plugins.is_empty())
        && (!is_automation || account.hub.automations.can_run())
        && (!(is_question || is_for_one || is_deed || is_plugin || is_project) || account.chat().is_none())
}

/// Never in a chat, also if everybody in it has a mailbox.
fn has_mail(account: &Account) -> bool {
    matches!(&account.works_for, WorksFor::Person { user, .. } if (account.hub.has_mail)(*user))
}

pub fn title(name: &str, input: &Value) -> String {
    if let Some(title) = served::title(name) {
        return title;
    }
    let title = match own(name) {
        Some(tool) => tool.title(input),
        // It was a tool once, and said what it did.
        None => input["what"].as_str().unwrap_or_default().to_owned(),
    };
    if title.is_empty() { name.replace('_', " ") } else { title }
}

/// Why this can't be used here.
pub fn missing(name: &str, talk: &Talk) -> String {
    // One that knows everything from the beginning also sees the tools of the one that it helps.
    match is_helper(talk) && own(name).is_some_and(|tool| !tool.is_offered(talk)) {
        true => {
            format!("Helpers can't use {name}. Say in your answer what is needed, and the one that you help does it")
        }
        false => format!("There is no tool called {name}"),
    }
}

/// Helpers do their one job and report back. They do not plan ahead or hand on work.
fn is_helper(talk: &Talk) -> bool {
    talk.shown.kind == ConversationKind::Helper
}

/// What somebody allowed for good, in their words. The keys are made where the permission is asked for.
pub fn about_permission(key: &str) -> String {
    if let Some(key) = stranger::permission_for(key) {
        return format!("Automatic handling: {}", about_permission(key));
    }
    if let Some(words) = hub_screens::about_permission(key).or_else(|| presses::about_permission(key)) {
        return words.into();
    }
    if let Some((_, action)) = key.strip_prefix("plugin:").and_then(|rest| rest.split_once(':')) {
        return format!("Let a plugin do “{action}” after reading private information");
    }
    if let Some((_, name)) = key.strip_prefix("message:").and_then(|rest| rest.split_once(':')) {
        return format!("Message {name}");
    }
    if let Some(address) = key.strip_prefix(hub_protocol::mail::SENDS_TO) {
        return format!("Send emails to {address}");
    }
    if let Some(words) = websites::about_right(key) {
        return words;
    }
    if let Some(host) = key.strip_prefix("web:") {
        return format!("Use {host} after reading private information");
    }
    if let Some((_, name)) = key.strip_prefix("connector:").and_then(|rest| rest.split_once(":tells:")) {
        return format!("Send private information to {name}");
    }
    if let Some((_, what)) = key.strip_prefix(computer::LENT).and_then(|rest| rest.split_once(':')) {
        let (_, name) = what.split_once(':').unwrap_or_default();
        return format!("Work on “{name}”, which someone shares with you");
    }
    let folder = key.strip_prefix("computer:").and_then(|rest| rest.split_once(':')).map(|(_, rest)| rest);
    let Some(rest) = folder else { return key.into() };
    let place = |folder: &str| match folder {
        computer::OWN_FOLDERS => "chats without a folder".to_owned(),
        folder => folder.to_owned(),
    };
    let to = |what: &str| rest.split_once(&format!(":{what}"));
    if let Some((folder, command)) = to("run:") {
        return format!("Run `{}` in {}", shortened(command, 80), place(folder));
    }
    let to_other =
        to(other_folder::READ).map(|found| ("Read", found)).or(to(other_folder::CHANGE).map(|it| ("Edit", it)));
    match to_other {
        Some((what, (folder, other))) => format!("{what} files in {other} while working in {}", place(folder)),
        None => format!("Edit files in {}", place(rest.trim_end_matches(":write"))),
    }
}

/// What somebody else gets to read.
const TO_PEOPLE: &[&str] = &[
    <mail::SendMail as Job>::NAME,
    <mail_invitation::SayWhetherTheyCome as Job>::NAME,
    <mail_guests::InviteGuests as Job>::NAME,
    <message::SendMessage as Job>::NAME,
];

/// Whether this tool writes to people, who can't forget what they have read.
pub fn tells_people(name: &str) -> bool {
    TO_PEOPLE.contains(&name)
}

/// The permission that this call needs, whether anybody has given it or not.
pub async fn permission(tool: &dyn Tool, work: &Work, input: &Value) -> Result<Option<Request>, Failure> {
    let asks = tool.permission(work, input).await?;
    if work.talk.from_outside { stranger::permission(tool, work, input, asks).await } else { Ok(asks) }
}

/// The permission still needed for this call, if any.
pub async fn missing_permission(tool: &dyn Tool, work: &Work, input: &Value) -> Result<Option<Request>, Failure> {
    if let Some(area) = tool.care_area()
        && !work.account.decide_themselves(area).await?
        && let Some(request) = tool.care(work, input).await?
    {
        // Each time, whatever the child has allowed before.
        return Ok(Some(Request { keys: vec![], can_always: false, always: None, for_carers: Some(area), ..request }));
    }
    let Some(request) = permission(tool, work, input).await? else { return Ok(None) };
    if work.talk.asks_first && TO_PEOPLE.contains(&tool.name()) {
        // They want to see each one, so nothing that was allowed before counts, and nothing can be allowed for later.
        return Ok(Some(Request { keys: vec![], can_always: false, always: None, ..request }));
    }
    still_asks(work, request).await
}

/// The same request, unless everything that it asks for was allowed before.
async fn still_asks(work: &Work, request: Request) -> Result<Option<Request>, Failure> {
    for key in &request.keys {
        if !work.account.books.is_allowed(work.talk.shown.id, key, request.can_always).await? {
            return Ok(Some(request));
        }
    }
    Ok(request.keys.is_empty().then_some(request))
}

/// Why a call has to wait until somebody asks for it, or says yes to a suggestion.
pub fn refused(tool: &dyn Tool, work: &Work, input: &Value) -> Result<(), Failure> {
    if !work.is_unasked() || !tool.changes() || FOR_IDEAS.contains(&tool.name()) {
        return Ok(());
    }
    match tool.cannot_undo(work, input)? {
        None => Ok(()),
        Some(why) => Err(Failure(format!(
            "{why}, and nobody has asked for it. Do without, or make it a part of what you suggest."
        ))),
    }
}

/// Runs a call that needs no permission or already has it. What not everyone may know leaves its mark before anybody sees it.
pub async fn run(tool: &dyn Tool, work: &Work, input: &Value) -> Result<Done, Failure> {
    note(tool, work, input).await;
    finish(tool, work, input, tool.run(work, input)).await
}

/// Goes on with a call once the person has filled in what a connector wants to know.
pub async fn go_on(
    tool: &served::Served,
    work: &Work,
    input: &Value,
    form: &Form,
    then: Then,
    said: &Said,
) -> Result<Done, Failure> {
    finish(tool, work, input, tool.go_on(work, form, then, said)).await
}

async fn finish(
    tool: &dyn Tool,
    work: &Work,
    input: &Value,
    running: impl Future<Output = Result<Output, Failure>>,
) -> Result<Done, Failure> {
    let (output, touched) = hub_index::watched(work.doer.does(running)).await;
    if tool.changes() {
        work.account.show_changes();
        // Also what a step did before it failed.
        let saved = saved::by(work, touched).await;
        work.show(|extras| extras.saved = saved);
    }
    let output = output?;
    if let Some(waits) = output.waits {
        return Ok(Done::Waits(waits));
    }
    work.mark(output.secrecy).await?;
    if work.is_recorded() && tool.changes() && !NO_DEEDS.contains(&tool.name()) {
        work.did(&tool.title(input)).await?;
    }
    Ok(Done::Said(output.text))
}

/// Lets people read in Activity what the AI looks at, changes and sends. Written down before it happens, so that it is
/// there also if the hub is switched off in the middle.
async fn note(tool: &dyn Tool, work: &Work, input: &Value) {
    let talk = &work.talk.shown;
    let title = hidden::text(&tool.title(input));
    let sent = tool.sent(work, input).await.unwrap_or_default();
    let sent: Vec<_> = sent.into_iter().map(|sent| Sent { what: hidden::text(&sent.what), ..sent }).collect();
    let deed = tool.changes().then_some(work.doer.deed);
    work.show(|extras| (extras.sent, extras.deed) = (sent.clone(), deed));
    let is_source = !tool.changes() && tool.name() != OPEN_TOOLS && !title.is_empty();
    let entry = Entry {
        sources: if is_source { vec![title.clone()] } else { vec![] },
        deeds: deed.into_iter().collect(),
        sent,
        ..work.account.part(talk, title)
    };
    if entry.sources.len() + entry.deeds.len() + entry.sent.len() > 0 {
        work.account.note(entry).await;
    }
}

/// What belongs to another home, or is seen by one, needs a yes that names the home. If it is theirs, always, and if it
/// is ours, once something private is involved. That everybody at home knows it anyway is no reason here.
fn reaching_homes(
    is_private: bool,
    owners: &[String],
    seen_by: &[String],
    exactly: impl Into<Exactly>,
) -> Option<Request> {
    let question = match (owners, seen_by) {
        ([], []) => return None,
        ([], _) if !is_private => return None,
        ([], homes) => format!("Change something that {} can see?", listed(homes)),
        (homes, _) => format!("Send this to {}?", listed(homes)),
    };
    let Exactly { details, code, .. } = exactly.into();
    Some(Request { question, details, code, ..Request::default() })
}

/// Writing where others read needs permission, unless whoever the AI works for has asked for it, see [`consent`]. The
/// question gets to know who they are.
async fn sharing(
    work: &Work,
    to: &[Spot],
    question: impl FnOnce(&str) -> String,
    exactly: impl Into<Exactly>,
) -> Result<Option<Request>, Failure> {
    let Exactly { details, code, already_there } = exactly.into();
    let account = &work.account;
    let (knows_more, others) = news(work, to);
    // Whoever may tell everyone at home here may also tell some of them.
    if others.is_empty() || account.books.is_allowed(work.talk.shown.id, WRITE_HOME, false).await? {
        return Ok(None);
    }
    let mut who = Vec::new();
    for spot in &others {
        who.push(spot.who(account).await?);
    }
    let who = listed(&who);
    let question = question(&who);
    let what = format!("{question}\n{details}\n{code}");
    let plan = consent::Plan { who: &who, what: &what, already_there: &already_there, is_question: false, knows_more };
    if consent::is_wanted(work, to, &plan).await? {
        return Ok(None);
    }
    let keys = others.iter().map(|spot| spot.key(account)).collect();
    Ok(Some(Request { keys, question, details, code, ..Request::default() }))
}

/// Those of these places where something from this conversation would be news to somebody. True if it knows more that they
/// may not know than what was said and given to the AI here.
fn news<'a>(work: &Work, to: &'a [Spot]) -> (bool, Vec<&'a Spot>) {
    let account = &work.account;
    // What a chat knows is no secret at home when everybody who lives there is in it, and none in a group when everybody
    // in the group is.
    let is_everybody_here = |spot: &Spot| {
        account.chat().is_some_and(|chat| match spot {
            Spot::There(Audience::Home) => chat.is_whole_home(),
            Spot::There(Audience::Circle(id)) => {
                account.groups.get(*id).is_some_and(|group| chat.has_all(&group.people))
            }
            Spot::There(Audience::Private) | Spot::New(_) => false,
        })
    };
    let without = |secrecy: &Secrecy| {
        let is_news = |spot: &&Spot| !is_everybody_here(spot) && !spot.may_know(account, secrecy);
        to.iter().filter(is_news).collect::<Vec<_>>()
    };
    let known = without(&work.secrecy());
    let knows_more = !known.is_empty();
    let mut news = if knows_more { known } else { without(&consent::of_the_talk(account)) };
    if let Some(home) = news.iter().position(|spot| **spot == Spot::HOME) {
        // That is everyone.
        news = vec![news[home]];
    }
    (knows_more, news)
}

/// Shortens a text to what fits, and says so.
pub fn cut(text: &str, longest: usize) -> String {
    match text.char_indices().nth(longest) {
        None => text.into(),
        Some((end, _)) => format!("{}\n[… cut off here, {} characters in total]", &text[..end], text.chars().count()),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{TOOLS, not_json, own, read, toolbox};

    /// What a conversation knows can leave it with these, so each of them asks before it does once that is private.
    const REACH_OTHERS: &[&str] = &[
        "change_data",
        "change_files",
        "arrange_photos",
        "remember",
        "request_feature",
        "write_page",
        "show",
        "save_element",
        "save_field",
        "save_screen",
        "use_devices",
        "save_plugin",
        "use_plugin",
        "save_project",
        "search_web",
        "open",
        "browser_open",
        "browser_use",
        "browser_confirm",
        "browser_take_over",
        "visit_site",
        "create_schedule",
        "change_schedule",
        "save_event",
        "delete_event",
        "attach",
        "use_people",
        "use_groups",
        "use_calendars",
        "use_posts",
        "use_photos",
        "use_sharing",
        "use_places",
        "use_history",
        "use_letters",
        "use_mailboxes",
        "use_house",
        "use_rooms",
        "use_electricity",
        "save_automation",
        "use_app",
        "use_hub",
        "use_assistant",
        "use_to_dos",
        "send_mail",
        "answer_invitation",
        "invite_guests",
        "set_automatic_reply",
        "send_message",
        "run_command",
        "use_page",
    ];

    /// These only look, stay with the person, or start work that is as private as the conversation. What parents read in
    /// an alert are words of the hub.
    const REACH_NOBODY: &[&str] = &[
        "open_automations",
        "remove_automation",
        "agenda",
        "answer_for",
        "ask_home",
        "ask_person",
        "alert_parents",
        "ask_who_sees",
        "bring_files",
        "browser_look",
        "change_mail",
        "copy_files",
        "delegate",
        "delete_mail_permanently",
        "describe_data",
        "edit_file",
        "browser_sites",
        "find_places",
        "find_photos_and_files",
        "find_text",
        "forget",
        "hand_over",
        "keep_file",
        "leave_out",
        "list_files",
        "look_at_command",
        "look_at_device",
        "look_at_mail_settings",
        "look_at_plugins",
        "look_at_thread_network",
        "notify",
        "open_screen",
        "open_tools",
        "plan",
        "preview_design",
        "query",
        "read_file",
        "read_letter",
        "remove_screen",
        "report",
        "run_python",
        "save_mail_rule",
        "save_to_hub",
        "run_script",
        "search",
        "search_files",
        "stop_command",
        "suggest",
        "tell",
        "unsubscribe",
        "use_computer",
        "whereabouts",
        "write_file",
        "write_mail",
    ];

    /// Whoever adds a tool has to choose. A test in the hub hides a word in a mail and has the AI try each of the first.
    #[test]
    fn choices_are_plain_names() {
        for tool in TOOLS.iter() {
            let schema = tool.definition().input.to_string();
            assert!(!schema.contains(r#""const""#), "{}: {schema}", tool.name());
        }
        let event = TOOLS.iter().find(|tool| tool.name() == "save_event").unwrap().definition().input;
        let mode = &event["properties"]["mode"];
        assert_eq!(mode["enum"], json!(["now", "try", "preview"]));
        assert!(mode["description"].as_str().unwrap().contains("- try: Changes nothing"), "{mode}");
    }

    #[test]
    fn it_is_known_which_tools_reach_others() {
        for tool in TOOLS.iter() {
            let is_in = |list: &[&str]| list.contains(&tool.name());
            assert!(is_in(REACH_OTHERS) != is_in(REACH_NOBODY), "Can {} reach others?", tool.name());
        }
    }

    #[test]
    fn broken_inputs_say_where() {
        let broken = "{\"path\": \"æøå.md\", \"statements\": [\"insert into notes values ('He said \"hi\"')\"]}";
        let failure = not_json(&broken.into()).unwrap_err().0;
        assert!(failure.contains("values ('He said \"hi\"')") && failure.contains("Near “"), "{failure}");
        assert!(not_json(&"{\"path\": \"æ".into()).unwrap_err().0.contains("“{\"path\": \"æ”"));
    }

    #[test]
    fn inputs_can_be_a_little_wrong() {
        let tool = own("open_tools").unwrap();
        let clean = tool.title(&json!({ "groups": ["events"] }));
        assert!(!clean.is_empty());
        assert_eq!(tool.title(&json!({ "groups": "events" })), clean);
        assert_eq!(tool.title(&json!({ "groups": ["events"], "why": null })), clean);
        let wrong = read::<toolbox::OpenTools>(&json!({ "group": ["events"] })).err().unwrap().0;
        assert!(wrong.contains("“groups” is missing"), "{wrong}");
        let tool = own("agenda").unwrap();
        let lost = tool.not_known(&json!({ "database": "home", "from": "2026-12-24", "to": "2026-12-26" }));
        assert!(lost.unwrap().contains("There is no field “to”. The fields are: "));
        // Those without any field have nothing to say about it.
        let open = TOOLS.iter().filter(|tool| tool.not_known(&json!({ "no_such_field": 1 })).is_none());
        let has_fields =
            |schema: &serde_json::Value| schema["properties"].as_object().is_some_and(|all| !all.is_empty());
        let open: Vec<_> = open.filter(|tool| has_fields(&tool.definition().input)).map(|tool| tool.name()).collect();
        assert_eq!(open, Vec::<&str>::new());
    }
}
