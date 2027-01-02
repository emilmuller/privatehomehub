//! What the house does automatically: files that people and the assistant write in TypeScript (`packages/home`).
//!
//! - **Every version is a row** in the database of those who see it (`house_automations`), so that an automation goes back
//!   with an undo, a restore point and a backup, and nobody else can read a personal one.
//! - **Nothing is saved that can't run.** `hub-typescript` makes JavaScript of a file and checks its types against the
//!   devices of this home. What it finds comes back with its line, for people and for the assistant.
//! - **The smart home runs them** (`hub-house`), next to the devices and without the hub. It gets all of them whenever one
//!   has changed or it has started, and says what each rule is doing (`now`).

mod heating;
mod importing;
mod names;
mod now;
mod old;
mod old_scenes;
mod routes;
mod scenes;
mod schedules;
mod sharing;
mod store;
mod trying;
mod weather;

use std::{
    collections::{BTreeSet, HashMap},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use futures::future::BoxFuture;
use hub_home::{Home, HomeError, PrivateHomes};
use hub_house_line::{Ask, InCode, Place, PreviewRow, Rooms, RuleFile, RulesPreview};
use hub_live::{Changed, Live, To};
use hub_plugins::{FromRules, Plugins, PluginsError};
use hub_protocol::{
    Audience, Person,
    house::{
        AUTOMATIONS, AUTOMATIONS_NOW, AskPreview, Automation, AutomationInside, AutomationState, AutomationVersion,
        CheckAutomation, CheckedAutomation, FLOORS, Floor, Mistake, Preview, PreviewDevice, ROOMS, Room,
        SaveAutomation, UseDevice,
    },
};
use hub_typescript::{Checker, Compiled, OfHome, Problem, Rules, compile};
use hub_vault::Vault;
use parking_lot::RwLock;
use serde_json::Value;
use tokio::sync::{Mutex, OnceCell, broadcast::error::RecvError};
use uuid::Uuid;

use importing::Import;
use now::Now;
pub use routes::router;
use store::Row;
pub use store::furnish;
pub use weather::Forecast;

/// What the assistant reads before it writes one.
const GUIDE: &str = include_str!("guide.md");
/// Until the next try when a database was away.
const LATER: Duration = Duration::from_secs(10);
/// So long after a file has begun, it has said whether it can.
const BEGINS_WITHIN: Duration = Duration::from_secs(8);

#[derive(Debug, thiserror::Error)]
pub enum RulesError {
    #[error("This automation doesn't exist")]
    NotFound,
    /// In words for people.
    #[error("{0}")]
    Refused(String),
    #[error(transparent)]
    Plugins(#[from] PluginsError),
    #[error(transparent)]
    Home(#[from] HomeError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

pub type Result<T, E = RulesError> = std::result::Result<T, E>;

/// Who looks at automations or changes them.
#[derive(Clone)]
pub struct Who {
    /// The databases that they see, each with who else does.
    pub sees: Vec<(Audience, Home)>,
    /// Nobody in particular, such as when the assistant works for everyone.
    pub person: Option<Uuid>,
    pub is_child: bool,
    /// The assistant does it for them.
    pub is_assistant: bool,
}

/// Who a version is from.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Maker {
    pub person: Option<Uuid>,
    pub assistant: bool,
}

impl From<&Who> for Maker {
    fn from(who: &Who) -> Self {
        Self { person: who.person, assistant: who.is_assistant }
    }
}

/// What became of a change.
#[derive(Debug, Clone)]
pub struct Saved {
    /// The new version, or none if nothing is new.
    pub version: Option<Uuid>,
    /// None if nothing was saved because of the mistakes.
    pub automation: Option<Automation>,
    pub checked: CheckedAutomation,
}

/// Something that an automation says to somebody.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub user: Uuid,
    pub person: Uuid,
    pub words: String,
    /// Which automation it is from.
    pub from: String,
}

/// How a message gets to somebody.
pub type Tell = Arc<dyn Fn(Message) -> BoxFuture<'static, ()> + Send + Sync>;

/// Cheap to clone.
#[derive(Clone)]
pub struct Automations(Arc<Inner>);

struct Inner {
    family: Home,
    private: PrivateHomes,
    vault: Vault,
    plugins: Plugins,
    live: Live,
    web: reqwest::Client,
    /// Where the compiler of TypeScript goes.
    tools: PathBuf,
    checker: OnceCell<Checker>,
    /// What the smart home should run, of everybody at home.
    running: RwLock<Vec<Running>>,
    /// Two changes at the same time could each be fine and not fit together.
    changing: Mutex<()>,
    import: Mutex<Option<Import>>,
    /// The rooms as the smart home has heard of them.
    rooms: Mutex<Option<Rooms>>,
}

struct Running {
    /// The account or the group that it belongs to. None if it's everybody's.
    owner: Option<Uuid>,
    row: Row,
    compiled: Result<Compiled, Vec<Problem>>,
}

/// An automation, and where it is kept.
struct Kept {
    audience: Audience,
    home: Home,
    row: Row,
}

impl Automations {
    pub fn new(
        (family, private): (Home, PrivateHomes),
        vault: Vault,
        plugins: Plugins,
        live: Live,
        web: reqwest::Client,
        tools: PathBuf,
    ) -> Self {
        Self(Arc::new(Inner {
            family,
            private,
            vault,
            plugins,
            live,
            web,
            tools,
            checker: OnceCell::new(),
            running: RwLock::default(),
            changing: Mutex::default(),
            import: Mutex::default(),
            rooms: Mutex::default(),
        }))
    }

    /// Somebody with an account, who uses an app.
    pub async fn somebody(&self, user: Uuid, person: Uuid, is_child: bool, is_assistant: bool) -> Result<Who> {
        let sees = self.0.private.everywhere(&self.0.family, user, person).await?;
        Ok(Who { sees, person: Some(person), is_child, is_assistant })
    }

    /// How to write an automation, with everything that it can use in this home, for the assistant.
    pub async fn guide(&self) -> Result<String> {
        let OfHome { devices, rooms, floors } = match self.of_home().await {
            Ok(here) => here,
            Err(why) => OfHome { devices: format!("// Nobody knows them right now: {why}"), ..OfHome::default() },
        };
        let module = |name: &str, types: &str| match types {
            "" => String::new(),
            types => format!("\n# The module \"{name}\"\n```ts\n{types}```\n"),
        };
        let here = [("devices", &*devices), ("rooms", &rooms), ("floors", &floors), ("home", hub_typescript::HOME)];
        Ok(format!("{GUIDE}{}", here.map(|(name, types)| module(name, types)).concat()))
    }

    /// Whether there is a smart home that could run them, also if it's away for a moment.
    pub fn can_run(&self) -> bool {
        self.0.plugins.is_smart_home_there() || !self.0.running.read().is_empty()
    }

    /// Everything that somebody may see: that of everyone at home first, because it also decides first.
    async fn all(&self, who: &Who) -> Result<Vec<Kept>> {
        let mut places = who.sees.clone();
        places.sort_by_key(|(audience, _)| rank(*audience));
        let mut all = Vec::new();
        for (audience, home) in places {
            let rows = store::list(&home).await?;
            all.extend(rows.into_iter().map(|row| Kept { audience, home: home.clone(), row }));
        }
        Ok(all)
    }

    async fn one(&self, who: &Who, id: Uuid) -> Result<Kept> {
        self.all(who).await?.into_iter().find(|kept| kept.row.automation == id).ok_or(RulesError::NotFound)
    }

    pub async fn list(&self, who: &Who) -> Result<Vec<Automation>> {
        let now = Now::of(self).await;
        Ok(self.all(who).await?.iter().map(|kept| self.shown(kept, &now)).collect())
    }

    fn shown(&self, Kept { audience, row, .. }: &Kept, now: &Now) -> Automation {
        let running = self.0.running.read();
        let known = running.iter().find(|running| running.row.automation == row.automation);
        let compiled = known.and_then(|known| known.compiled.as_ref().ok());
        let mistakes = known.and_then(|known| known.compiled.as_ref().err());
        let (state, problem) = match (row.is_on, mistakes, now.problem(&row.file)) {
            (false, ..) => (AutomationState::Off, None),
            (_, Some(mistakes), _) => (AutomationState::Broken, mistakes.first().map(|mistake| mistake.words.clone())),
            (.., Some(Some(problem))) => (AutomationState::Broken, Some(problem)),
            (.., Some(None)) => (AutomationState::On, None),
            (.., None) => (AutomationState::Unknown, None),
        };
        // It runs, and still something in it fails.
        let problem = problem
            .or_else(|| now.rules(&row.file, |_| None).into_iter().find_map(|rule| rule.problem).filter(|_| row.is_on));
        Automation {
            id: row.automation,
            file: row.file.clone(),
            name: row.name.clone(),
            about: row.about.clone(),
            audience: *audience,
            state,
            problem,
            uses: compiled.map(|compiled| now.used(&compiled.devices)).unwrap_or_default(),
            makes: now.made_by(&row.file),
            ran_at: now.ran_at(&row.file),
            changed_at: row.created_at.to_jiff(),
            changed_by: row.made_by,
            by_assistant: row.by_assistant,
        }
    }

    /// Everything about one of them.
    pub async fn look(&self, who: &Who, id: Uuid) -> Result<AutomationInside> {
        let all = self.all(who).await?;
        let kept = all.iter().find(|kept| kept.row.automation == id).ok_or(RulesError::NotFound)?;
        let (now, row) = (Now::of(self).await, &kept.row);
        let name = |file: &str| all.iter().find(|kept| kept.row.file == file).map(|kept| kept.row.name.clone());
        let versions = store::versions(&kept.home, id).await?.into_iter().map(|row| AutomationVersion {
            id: row.id,
            name: row.name,
            code: row.code,
            why: row.why,
            is_on: row.is_on,
            at: row.created_at.to_jiff(),
            by: row.made_by,
            by_assistant: row.by_assistant,
        });
        Ok(AutomationInside {
            automation: self.shown(kept, &now),
            code: row.code.clone(),
            mistakes: self.mistakes(&all, kept.audience, &row.file, &row.code).await?.mistakes,
            rules: now.rules(&row.file, name),
            own: now.own(&row.file).into_iter().map(|(_, device)| device).collect(),
            did: now.did(&row.file),
            versions: versions.collect(),
            time_zone: self.0.family.time_zone().await?,
        })
    }

    pub async fn check(&self, who: &Who, check: &CheckAutomation) -> Result<CheckedAutomation> {
        let all = self.all(who).await?;
        let known = check.id.map(|id| all.iter().find(|kept| kept.row.automation == id).ok_or(RulesError::NotFound));
        let (row, audience) = match known.transpose()? {
            Some(known) => (known.row.clone(), known.audience),
            None => (Row::new(Uuid::now_v7(), NEW.into(), String::new()), check.audience),
        };
        self.checked(who, &all, audience, &Row { code: check.code.clone(), ..row }).await
    }

    /// What is wrong with this version of an automation: in its code, and then in what it does.
    async fn checked(&self, who: &Who, all: &[Kept], audience: Audience, row: &Row) -> Result<CheckedAutomation> {
        let mut checked = self.mistakes(all, audience, &row.file, &row.code).await?;
        if checked.mistakes.is_empty() {
            match self.try_out(who, audience, row).await {
                Ok(tried) => (checked.mistakes, checked.tests) = (tried.mistakes, tried.tests),
                Err(error) if checked.unchecked.is_none() => checked.unchecked = Some(error.to_string()),
                Err(_) => {}
            }
        }
        Ok(checked)
    }

    /// What is wrong with this code as the content of a file, for whoever may see `all`.
    async fn mistakes(&self, all: &[Kept], audience: Audience, file: &str, code: &str) -> Result<CheckedAutomation> {
        // One for everyone can't use a personal one, which nobody else may know of.
        let is_seen = |kept: &&Kept| kept.audience == Audience::Home || kept.audience == audience;
        let mut files: HashMap<&str, &str> =
            all.iter().filter(is_seen).map(|kept| (kept.row.file.as_str(), kept.row.code.as_str())).collect();
        let before = files.insert(file, code);
        let found = |mistakes: Vec<Problem>| mistakes.into_iter().map(mistake).collect();
        if let Err(mistakes) = compile(code, |name| name != file && files.contains_key(name)) {
            return Ok(CheckedAutomation { mistakes: found(mistakes), ..CheckedAutomation::default() });
        }
        let mut checked = CheckedAutomation::default();
        let here = match self.of_home().await {
            Ok(here) => here,
            Err(why) => return Ok(CheckedAutomation { unchecked: Some(why.to_string()), ..checked }),
        };
        let checker = match self.checker().await {
            Ok(checker) => checker,
            Err(why) => return Ok(CheckedAutomation { unchecked: Some(why), ..checked }),
        };
        // Those that it uses, and those that use it: a change can be fine here and break something there.
        let uses: HashMap<&str, Compiled> =
            files.iter().map(|(name, code)| (*name, compile(code, |_| true).unwrap_or_default())).collect();
        let mut needed: BTreeSet<&str> = [file].into();
        let mut last = 0;
        while last != needed.len() {
            last = needed.len();
            for (name, Compiled { imports, .. }) in &uses {
                let is_used = |other: &String| needed.contains(other.as_str());
                if imports.iter().any(is_used) {
                    needed.insert(name);
                }
                if needed.contains(name) {
                    needed.extend(
                        imports.iter().filter_map(|other| files.get_key_value(other.as_str())).map(|(name, _)| *name),
                    );
                }
            }
        }
        // One for everyone runs apart from those that only some people can see, and gives them less.
        let lends = |name: &str| {
            let of_everyone = |kept: &Kept| kept.audience == Audience::Home && kept.row.file == name;
            audience != Audience::Home && name != file && all.iter().any(of_everyone)
        };
        let check = async |files: &HashMap<&str, &str>| {
            let some = needed.iter().filter_map(|name| Some((*name, *files.get(name)?)));
            let (lenders, own): (Vec<_>, Vec<_>) = some.partition(|(name, _)| lends(name));
            let lender = |(name, code)| (name, code, uses.get(name).map(|its| its.exports.clone()).unwrap_or_default());
            checker.check(Rules { files: own, lenders: lenders.into_iter().map(lender).collect() }, &here).await
        };
        match check(&files).await {
            Ok(found) => {
                let is_here = |name: &str| name == file;
                checked.mistakes =
                    found.iter().filter(|(name, _)| is_here(name)).map(|(_, one)| mistake(one.clone())).collect();
                if found.iter().any(|(name, _)| !is_here(name)) {
                    // Only what is wrong because of this change is a matter of this file.
                    let old = match before {
                        Some(before) => {
                            files.insert(file, before);
                            check(&files).await.unwrap_or_default()
                        }
                        None => Vec::new(),
                    };
                    let is_new = |one: &&(String, Problem)| !is_here(&one.0) && !old.contains(one);
                    checked.mistakes.extend(found.iter().filter(is_new).map(|(name, one)| Mistake {
                        line: 0,
                        column: 0,
                        words: format!(
                            "“{name}” uses this and wouldn't work any more. Line {}: {}",
                            one.line, one.words
                        ),
                    }));
                }
            }
            Err(error) => checked.unchecked = Some(error.to_string()),
        }
        Ok(checked)
    }

    /// The compiler of TypeScript. The first time, the hub downloads it.
    async fn checker(&self) -> Result<Checker, String> {
        let get = async || hub_libraries::typescript(&self.0.web, &self.0.tools).await.map(Checker::new);
        let checker = self.0.checker.get_or_try_init(get).await;
        checker.cloned().map_err(|error| format!("The TypeScript compiler couldn't be downloaded: {error}"))
    }

    /// The types of what there is in this home, by the names that it has in code.
    async fn of_home(&self) -> Result<OfHome> {
        let InCode { types, rooms, floors, .. } = self.0.plugins.ask_smart_home(&Ask::InCode).await?;
        let layout = self.0.plugins.layout().await?;
        let said = |words: String, name: &String, kind: &str| {
            let words = words.replace("*/", "* /");
            format!("/** {words} */\nexport declare const {name}: import(\"home\").{kind};\n")
        };
        let room = |room: &Room| {
            let on = room.floor.and_then(|id| layout.floor(id)).map(|floor| format!(", on the floor “{}”", floor.name));
            Some(said(format!("{}{}", room.name, on.unwrap_or_default()), rooms.get(&room.id)?, "Room"))
        };
        let floor = |floor: &Floor| Some(said(floor.name.clone(), floors.get(&floor.id)?, "Floor"));
        // A file without any export would be no module.
        let module = |names: String| if names.is_empty() { "export {};\n".to_owned() } else { names };
        Ok(OfHome {
            devices: format!("{types}\n{}", self.people().await?),
            rooms: module(layout.rooms.iter().filter_map(room).collect()),
            floors: module(layout.floors.iter().filter_map(floor).collect()),
        })
    }

    /// The names that `tell` takes.
    async fn people(&self) -> Result<String> {
        let people = self.0.family.people().await?;
        let names: BTreeSet<String> = called(&people).into_iter().map(|(name, _)| name).collect();
        let names: String = names.into_iter().map(|name| format!("    {}: true;\n", Value::from(name))).collect();
        Ok(format!("declare module \"home\" {{\n  interface People {{\n{names}  }}\n}}\n"))
    }

    /// Saves a new version if nothing is wrong with it, and has the smart home run it. Says what is wrong otherwise.
    pub async fn save(&self, who: &Who, new: SaveAutomation) -> Result<Saved> {
        self.save_as(who, new, true).await
    }

    /// With `has_types`, the compiler of TypeScript looks at new code.
    async fn save_as(&self, who: &Who, new: SaveAutomation, has_types: bool) -> Result<Saved> {
        let _changing = self.0.changing.lock().await;
        let all = self.all(who).await?;
        let known = new
            .id
            .map(|id| all.iter().find(|kept| kept.row.automation == id).ok_or(RulesError::NotFound))
            .transpose()?;
        let audience = known.map_or(new.audience.unwrap_or(Audience::OF_NEW), |known| known.audience);
        may_change(who, audience)?;
        let mut row = match known {
            Some(known) => known.row.clone(),
            None => {
                let name = new.name.as_deref().map(str::trim).filter(|name| !name.is_empty());
                let name = name.ok_or_else(|| RulesError::Refused("An automation needs a name".into()))?;
                let id = Uuid::now_v7();
                Row::new(id, self.new_file(name, audience, id).await?, name.into())
            }
        };
        let before = row.clone();
        let SaveAutomation { name, about, code, is_on, why, anyway, .. } = new;
        row.name = name.map(|name| name.trim().to_owned()).filter(|name| !name.is_empty()).unwrap_or(row.name);
        row.about = about.map(|about| about.trim().to_owned()).unwrap_or(row.about);
        row.code = code.unwrap_or(row.code);
        row.is_on = is_on.unwrap_or(row.is_on);
        row.why = why.trim().to_owned();
        let mut checked = CheckedAutomation::default();
        // Turning off one that doesn't work must always be possible.
        if has_types && (row.code != before.code || (row.is_on && !before.is_on)) {
            checked = match row.code == before.code {
                // It was tried when somebody saved it.
                true => self.mistakes(&all, audience, &row.file, &row.code).await?,
                false => self.checked(who, &all, audience, &row).await?,
            };
            let can_run = || compile(&row.code, |_| true).is_ok();
            if !checked.mistakes.is_empty() && !(anyway && can_run()) {
                return Ok(Saved { version: None, automation: None, checked });
            }
        }
        let home = match known {
            Some(known) => known.home.clone(),
            None => {
                let there = who.sees.iter().find(|(its, _)| *its == audience);
                there.map(|(_, home)| home.clone()).ok_or(RulesError::NotFound)?
            }
        };
        let is_new = Row { why: before.why.clone(), ..row.clone() } != before;
        let mut version = None;
        if known.is_none() || is_new {
            version = Some(store::save(&home, &row, who.into()).await?);
            self.sync().await?;
        }
        let automation = self.begun(who, row.automation).await?;
        Ok(Saved { version, automation: Some(automation), checked })
    }

    /// How an automation is, once the smart home has begun with it.
    async fn begun(&self, who: &Who, id: Uuid) -> Result<Automation> {
        let kept = self.one(who, id).await?;
        let begin = tokio::time::Instant::now();
        loop {
            let shown = self.shown(&kept, &Now::of(self).await);
            let is_open = shown.state == AutomationState::Unknown && self.0.plugins.is_smart_home_there();
            if !is_open || begin.elapsed() > BEGINS_WITHIN {
                return Ok(shown);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// The name of a file for something new. Everybody could see that of a personal one in the history of a lamp, so it says
    /// nothing.
    async fn new_file(&self, name: &str, audience: Audience, id: Uuid) -> Result<String> {
        if audience != Audience::Home {
            return Ok(format!("personal-{}", &id.simple().to_string()[20..]));
        }
        // One that was everybody's can be somebody's own by now, and it has kept its name.
        let places = self.everywhere().await?;
        let base = file_name(name);
        let mut file = base.clone();
        for number in 2.. {
            let mut is_free = file != NEW;
            for (_, home) in &places {
                is_free = is_free && !store::is_taken(home, &file).await?;
            }
            if is_free {
                break;
            }
            file = format!("{base}-{number}");
        }
        Ok(file)
    }

    /// Lets something do what it can that only a private automation has.
    pub async fn use_own(&self, who: &Who, id: Uuid, device: Uuid, does: UseDevice) -> Result<()> {
        let kept = self.one(who, id).await?;
        let now = Now::of(self).await;
        let mut own = now.own(&kept.row.file).into_iter();
        let (row, device) = own.find(|(_, own)| own.id == device).ok_or(RulesError::NotFound)?;
        let command = does.command.check(&device).map_err(RulesError::Refused)?;
        if device.needs_care(&command) && !does.confirmed {
            return Err(RulesError::Refused(format!(
                "Someone has to confirm “{}” for {}",
                command.does(),
                device.name
            )));
        }
        self.0.plugins.ask_smart_home::<Value>(&Ask::Do { row: row.into(), command }).await?;
        Ok(())
    }

    /// Deletes one, and says which version that is, for going back.
    pub async fn remove(&self, who: &Who, id: Uuid, why: &str) -> Result<Uuid> {
        let _changing = self.0.changing.lock().await;
        let kept = self.one(who, id).await?;
        may_change(who, kept.audience)?;
        let gone = Row { removed: true, why: why.into(), ..kept.row };
        let version = store::save(&kept.home, &gone, who.into()).await?;
        self.sync().await?;
        Ok(version)
    }

    /// Where a version is, and of which automation it is one. Also of one that was deleted.
    async fn version<'a>(&self, who: &'a Who, version: Uuid) -> Result<(&'a Home, Uuid)> {
        for (audience, home) in &who.sees {
            if let Some(automation) = store::of(home, version).await? {
                may_change(who, *audience)?;
                return Ok((home, automation));
            }
        }
        Err(RulesError::NotFound)
    }

    /// Goes back to an earlier version.
    pub async fn restore(&self, who: &Who, version: Uuid) -> Result<Automation> {
        let _changing = self.0.changing.lock().await;
        let (home, automation) = self.version(who, version).await?;
        store::restore(home, version, who.into()).await?;
        self.sync().await?;
        self.begun(who, automation).await
    }

    /// Undoes the change that made this version. Refused if it doesn't count any more.
    pub async fn undo(&self, who: &Who, version: Uuid) -> Result<()> {
        let _changing = self.0.changing.lock().await;
        let (home, automation) = self.version(who, version).await?;
        store::undo(home, automation, version, who.into()).await?;
        self.sync().await
    }

    /// The account or the group that an automation of theirs belongs to. None if it's everybody's.
    async fn owner(&self, who: &Who, audience: Audience) -> Result<Option<Uuid>> {
        Ok(match audience {
            Audience::Home => None,
            Audience::Circle(circle) => Some(circle),
            Audience::Private => {
                let owners = self.0.vault.owners().await.map_err(|error| RulesError::Refused(error.to_string()))?;
                owners.into_iter().find(|(_, person)| Some(*person) == who.person).map(|(user, _)| user)
            }
        })
    }

    /// Every database that can have automations, with the account or the group that it belongs to.
    async fn everywhere(&self) -> Result<Vec<(Option<Uuid>, Home)>> {
        let mut all = vec![(None, self.0.family.clone())];
        let circles = self.0.private.circles().all().into_iter().map(|circle| circle.id);
        let owners = self.0.vault.owners().await.map_err(|error| RulesError::Refused(error.to_string()))?;
        for owner in circles.chain(owners.into_iter().map(|(user, _)| user)) {
            if let Some(place) = self.0.private.open_if_there(owner).await? {
                all.push((Some(owner), place.home.clone()));
            }
        }
        Ok(all)
    }

    /// Those of everybody at home, in the order in which they decide. Also those that are off.
    async fn everything(&self) -> Result<Vec<(Option<Uuid>, Row)>> {
        let mut all = Vec::new();
        for (owner, home) in self.everywhere().await? {
            all.extend(store::list(&home).await?.into_iter().map(|row| (owner, row)));
        }
        Ok(all)
    }

    /// Has the smart home run what is there now.
    async fn sync(&self) -> Result<()> {
        let all = self.everything().await?;
        self.wait_again(&all.iter().map(|(_, row)| row.automation).collect::<Vec<_>>()).await?;
        let new = compiled(all);
        let ask = Ask::Rules { files: files(&new) };
        let changed = {
            let mut running = self.0.running.write();
            let is_in = |all: &[Running], one: &Running| {
                all.iter().any(|other| (other.owner, &other.row) == (one.owner, &one.row))
            };
            let is_changed = |one: &&Running| !(is_in(&running, one) && is_in(&new, one));
            let changed: BTreeSet<Option<Uuid>> =
                running.iter().chain(&new).filter(is_changed).map(|one| one.owner).collect();
            *running = new;
            changed
        };
        if self.0.plugins.is_smart_home_there() {
            self.0.plugins.ask_smart_home::<Value>(&ask).await?;
        }
        self.tell_owners(changed);
        Ok(())
    }

    /// Only those hear that something is new with an automation who can see it.
    fn tell_owners(&self, owners: BTreeSet<Option<Uuid>>) {
        for owner in owners {
            self.0.live.tell(owner.map_or(To::Everyone, To::User), AUTOMATIONS_NOW);
        }
    }

    /// All that there are, as they would be with this version of one of them.
    async fn with(&self, who: &Who, audience: Audience, row: Row) -> Result<Vec<(Option<Uuid>, Row)>> {
        let mut all = self.everything().await?;
        match all.iter_mut().find(|(_, known)| known.automation == row.automation) {
            Some((_, known)) => *known = row,
            None => {
                let owner = self.owner(who, audience).await?;
                // Those of one owner are in the order in which they were made, and this is the last one.
                let last = all.iter().rposition(|(its, _)| *its == owner);
                let end = last.map_or(if owner.is_none() { 0 } else { all.len() }, |last| last + 1);
                all.insert(end, (owner, row));
            }
        }
        Ok(all)
    }

    /// What a change would have done in the last days, next to what the automations do now. It changes nothing.
    pub async fn preview(&self, who: &Who, ask: &AskPreview) -> Result<Preview> {
        const DAYS: u32 = 7;
        let known = match ask.id {
            Some(id) => Some(self.one(who, id).await?),
            None => None,
        };
        let audience = known.as_ref().map_or(ask.audience, |known| known.audience);
        may_change(who, audience)?;
        let mut row = known.map_or_else(|| Row::new(Uuid::now_v7(), NEW.into(), String::new()), |known| known.row);
        row.code = ask.code.clone().unwrap_or(row.code);
        row.is_on = ask.is_on.unwrap_or(row.is_on);
        if let Err(mistakes) = compile(&row.code, |_| true) {
            let first = mistakes.into_iter().next().map(|mistake| format!("Line {}: {}", mistake.line, mistake.words));
            return Err(RulesError::Refused(first.unwrap_or_else(|| "This isn't TypeScript".into())));
        }
        let about = row.file.clone();
        let all = self.with(who, audience, row).await?;
        let days = ask.days.unwrap_or(DAYS);
        let ask = Ask::Preview { files: files(&compiled(all)), about: vec![about], days };
        let RulesPreview { from, to, stopped_at, rows, messages, problems } =
            self.0.plugins.ask_smart_home(&ask).await?;
        let ids = Now::of(self).await;
        let device = |PreviewRow { key, name, kind, unit, before, after }| PreviewDevice {
            id: ids.row(&key),
            name,
            kind,
            unit,
            is_different: before != after,
            before,
            after,
        };
        let mut devices: Vec<PreviewDevice> = rows.into_iter().map(device).collect();
        devices.sort_by_key(|device| !device.is_different);
        let time_zone = self.0.family.time_zone().await?;
        Ok(Preview { from, to, stopped_at, devices, messages, problems, time_zone })
    }

    /// Tells the smart home about the rooms if they are different now, or if it has just come.
    async fn say_rooms(&self, is_new: bool) -> Result<()> {
        if !self.0.plugins.is_smart_home_there() {
            return Ok(());
        }
        let mut said = self.0.rooms.lock().await;
        let rooms = self.0.plugins.rooms().await?;
        if is_new || said.as_ref() != Some(&rooms) {
            self.0.plugins.ask_smart_home::<Value>(&Ask::Rooms { rooms: rooms.clone() }).await?;
            *said = Some(rooms);
        }
        Ok(())
    }

    async fn say_place(&self) -> Result<()> {
        let at = self.0.family.location().await?.map(|location| (location.latitude, location.longitude));
        let place = Place { at, time_zone: self.0.family.time_zone().await? };
        if self.0.plugins.is_smart_home_there() {
            self.0.plugins.ask_smart_home::<Value>(&Ask::Place { place }).await?;
        }
        Ok(())
    }

    /// Keeps the smart home up to date, for as long as the hub runs.
    pub async fn keep_up(self, tell: Tell) {
        self.clear_imports().await;
        let (mut news, mut from_rules) = (self.0.live.listen_for_all(), self.0.plugins.from_rules());
        let (mut is_stale, mut has_moved) = (true, true);
        // Whether the rooms may be different, and whether the smart home may know none of them.
        let (mut has_rooms, mut is_new) = (true, true);
        loop {
            if has_rooms {
                // Before the automations, which may use a new one.
                let said = self.say_rooms(is_new).await;
                has_rooms = said.inspect_err(|error| tracing::warn!("The rooms can't be said: {error}")).is_err();
                is_new &= has_rooms;
            }
            if has_moved {
                has_moved = self
                    .say_place()
                    .await
                    .inspect_err(|error| tracing::warn!("Where the home is can't be said: {error}"))
                    .is_err();
            }
            if is_stale {
                let _changing = self.0.changing.lock().await;
                is_stale = self
                    .sync()
                    .await
                    .inspect_err(|error| tracing::warn!("The automations can't be read: {error}"))
                    .is_err();
            }
            tokio::select! {
                changed = news.next() => match changed {
                    None => return,
                    Some(Changed::Everything) => (is_stale, has_moved, has_rooms) = (true, true, true),
                    Some(Changed::Topics(topics)) => {
                        is_stale |= topics.contains(AUTOMATIONS);
                        has_moved |= topics.contains("places");
                        has_rooms |= [ROOMS, FLOORS, "house_places", "entities"].iter().any(|it| topics.contains(*it));
                    }
                },
                said = from_rules.recv() => match said {
                    Ok(FromRules::Connected) => {
                        (is_stale, has_moved, has_rooms, is_new) = (true, true, true, true);
                        self.0.live.tell(To::Everyone, AUTOMATIONS_NOW);
                    }
                    Ok(FromRules::Lost) => self.0.live.tell(To::Everyone, AUTOMATIONS_NOW),
                    Ok(FromRules::New { files }) => {
                        let is_new = |one: &&Running| files.contains(&one.row.file);
                        let owners = self.0.running.read().iter().filter(is_new).map(|one| one.owner).collect();
                        self.tell_owners(owners);
                    }
                    Ok(FromRules::Message { file, whom, words }) => {
                        if let Err(error) = self.deliver(&tell, &file, &whom, &words).await {
                            tracing::warn!("A message of an automation wasn't delivered: {error}");
                        }
                    }
                    Err(RecvError::Lagged(_)) => self.0.live.tell(To::Everyone, AUTOMATIONS_NOW),
                    Err(RecvError::Closed) => return,
                },
                () = tokio::time::sleep(LATER), if is_stale || has_moved || has_rooms => {}
            }
        }
    }

    async fn deliver(&self, tell: &Tell, file: &str, whom: &str, words: &str) -> Result<()> {
        let (owner, name) = {
            let running = self.0.running.read();
            let Some(running) = running.iter().find(|running| running.row.file == file) else { return Ok(()) };
            (running.owner, running.row.name.clone())
        };
        let names = called(&self.0.family.people().await?);
        let circle =
            owner.and_then(|owner| self.0.private.circles().all().into_iter().find(|circle| circle.id == owner));
        let owners = self.0.vault.owners().await.map_err(|error| RulesError::Refused(error.to_string()))?;
        for (user, person) in owners {
            let is_meant = whom == "everyone" || names.iter().any(|(name, of)| *of == person && name == whom);
            // A group is for surprises, too.
            let is_in = circle.as_ref().is_none_or(|circle| circle.people.contains(&person));
            if !is_meant || !is_in {
                continue;
            }
            // Others don't learn what a personal one is called.
            let is_seen = owner.is_none() || owner == Some(user) || circle.is_some();
            let from = if is_seen { name.clone() } else { "Someone's personal automation".into() };
            tell(Message { user, person, words: words.into(), from }).await;
        }
        Ok(())
    }
}

/// What people are called in the code: their whole name, and their first name if nobody else has it.
fn called(people: &[Person]) -> Vec<(String, Uuid)> {
    let first = |person: &Person| person.name.split_whitespace().next().unwrap_or_default().to_owned();
    let mut names = Vec::new();
    for person in people {
        names.push((person.name.clone(), person.id));
        let short = first(person);
        if short != person.name && people.iter().filter(|other| first(other) == short).count() == 1 {
            names.push((short, person.id));
        }
    }
    names
}

/// Makes JavaScript of each that is on. One for everyone can't use a personal one.
fn compiled(mut all: Vec<(Option<Uuid>, Row)>) -> Vec<Running> {
    all.retain(|(_, row)| row.is_on);
    let names: HashMap<String, Option<Uuid>> = all.iter().map(|(owner, row)| (row.file.clone(), *owner)).collect();
    let is_seen = |owner: Option<Uuid>, name: &str| names.get(name).is_some_and(|its| its.is_none() || *its == owner);
    let running = all.into_iter().map(|(owner, row)| {
        let compiled = compile(&row.code, |name| is_seen(owner, name));
        Running { owner, row, compiled }
    });
    running.collect()
}

/// Those that can run, for the smart home.
fn files(running: &[Running]) -> Vec<RuleFile> {
    let file = |Running { owner, row, compiled }: &Running| {
        let Compiled { code, imports, devices, rooms, floors, exports, .. } = compiled.as_ref().ok()?;
        Some(RuleFile {
            name: row.file.clone(),
            version: blake3::hash(row.code.as_bytes()).to_hex()[..16].to_owned(),
            code: code.clone(),
            imports: imports.clone(),
            devices: devices.clone(),
            rooms: rooms.clone(),
            floors: floors.clone(),
            is_private: owner.is_some(),
            seen_by: owner.map(|owner| owner.to_string()),
            exports: exports.clone(),
        })
    };
    running.iter().filter_map(file).collect()
}

/// The name of a file that isn't saved yet.
const NEW: &str = "new";

/// What everyone at home has decides before what a group has, and that before what somebody has for themselves.
fn rank(audience: Audience) -> u8 {
    match audience {
        Audience::Home => 0,
        Audience::Circle(_) => 1,
        Audience::Private => 2,
    }
}

fn may_change(who: &Who, audience: Audience) -> Result<()> {
    if who.is_child && audience == Audience::Home {
        return Err(RulesError::Refused("Ask a parent to change this".into()));
    }
    Ok(())
}

fn mistake(Problem { line, column, words }: Problem) -> Mistake {
    Mistake { line, column, words }
}

/// Such as `evening-lights`.
fn file_name(name: &str) -> String {
    let letters: String = name.chars().map(|letter| if letter.is_alphanumeric() { letter } else { ' ' }).collect();
    let words: Vec<&str> = letters.split_whitespace().take(6).collect();
    if words.is_empty() { "automation".into() } else { words.join("-").to_lowercase() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_have_names_that_people_can_read() {
        assert_eq!(file_name("Evening lights"), "evening-lights");
        assert_eq!(file_name("  Når vi kommer hjem!  "), "når-vi-kommer-hjem");
        assert_eq!(file_name("“?”"), "automation");
    }

    #[test]
    fn people_go_by_their_first_name_if_it_is_clear() {
        let person = |name: &str| Person { id: Uuid::now_v7(), name: name.into() };
        let of = |names: &[&str]| {
            let people: Vec<_> = names.iter().map(|name| person(name)).collect();
            called(&people).into_iter().map(|(name, _)| name).collect::<Vec<_>>()
        };
        assert_eq!(of(&["Bob Berg", "Rose"]), ["Bob Berg", "Bob", "Rose"]);
        assert_eq!(of(&["Anna Berg", "Anna Dahl"]), ["Anna Berg", "Anna Dahl"]);
        assert_eq!(of(&["Anna", "Anna Dahl"]), ["Anna", "Anna Dahl"]);
    }

    /// The files in the guide, as somebody would save them.
    fn examples() -> Vec<&'static str> {
        GUIDE.split("```ts\n").skip(1).filter_map(|rest| rest.split("```").next()).collect()
    }

    #[test]
    fn the_examples_in_the_guide_can_run() {
        assert_eq!(examples().len(), 7);
        for code in examples() {
            compile(code, |_| false).unwrap_or_else(|mistakes| panic!("{mistakes:?} in\n{code}"));
        }
    }

    #[tokio::test]
    #[ignore = "gets the TypeScript compiler from the internet"]
    async fn the_examples_in_the_guide_are_right() {
        const DEVICES: &str = "import type { BatteryPowered, Button, DimmableLight, MotionSensor, Plug, PowerMeter, \
            TemperatureSensor, Valve } from \"home\";
            export declare const hallLamp: DimmableLight;
            export declare const hallSensor: MotionSensor;
            export declare const bedroomButton: Button & BatteryPowered;
            export declare const readingLamp: DimmableLight;
            export declare const washerPlug: Plug & PowerMeter;
            export declare const gardenValve: Valve;
            export declare const waterButton: Button;
            export declare const bedroomHeater: Plug;
            export declare const bedroomSensor: TemperatureSensor;
            export declare const bathroomHeater: Plug;
            export declare const bathroomSensor: TemperatureSensor;";
        let folder = tempfile::tempdir().unwrap();
        let checker =
            hub_libraries::typescript(&reqwest::Client::new(), folder.path()).await.map(Checker::new).unwrap();
        let here = OfHome { devices: DEVICES.into(), ..OfHome::default() };
        for code in examples() {
            let mistakes = checker.check([("example", code)], &here).await.unwrap();
            assert!(mistakes.is_empty(), "{mistakes:?} in\n{code}");
        }
    }
}
