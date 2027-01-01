//! Runs the program of a screen.
//!
//! It runs in QuickJS without files, network or anything else but SQL on the databases it is for. It has a thread of
//! its own, and a query waits there for the answer. Everything one touch does is one transaction.

use std::{
    borrow::Cow,
    collections::{BTreeSet, HashMap, HashSet},
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use futures::future::try_join_all;
use hub_home::{
    Home, HomeConnection,
    rooms::Kept,
    sql::{self, Trouble},
};
use hub_plugins::Plugins;
use hub_protocol::{
    Audience,
    customize::{SPOTS, built_in, is_spot},
    house::Command,
    screens::{Dated, Doing, Glance, Look, Noticed, OfElement, Question},
};
use jiff::{Timestamp, ToSpan, ZonedDateTime, civil::Date, tz::TimeZone};
use rquickjs::{CatchResultExt, Context, Ctx, Exception, Function, Runtime, context::EvalOptions};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sqlx::{Connection, PgConnection, postgres::types::Oid};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

use crate::{
    Brings, ScreenError,
    brings::Offered,
    check, dates,
    elements::{self, is_element},
    handed::{There, ask_before_telling, texts_in},
    uses::{Asked, Found, Use, Uses},
};

/// People wait for it, so a screen that takes longer is broken.
const LONGEST: Duration = Duration::from_secs(10);
const TOO_LONG: &str = "It took too long";
const OVERTAKEN: &str = "Someone else changed this at the same time. Try again";
const LONGEST_STATEMENT: Duration = Duration::from_secs(5);
const MEMORY: usize = 64 * 1024 * 1024;
/// So much of what somebody can pick is tried out before anybody sees a program, and so many of its widgets.
const MOST_PICKS: usize = 16;
const MOST_WIDGETS: usize = 12;
const MOST_ROWS: usize = 5000;
/// Somebody else can change the same in the meantime, or the room can be closed. Nothing has happened then, so it is done
/// again.
const TRIES: u32 = 4;

/// The databases a screen works with.
#[derive(Clone, Copy)]
pub struct Reach<'a> {
    /// Whose screen it is.
    pub audience: Audience,
    /// Where the screen itself is kept, and all it can change.
    pub own: &'a Home,
    /// What a private screen can read as well. A shared one has nothing here, because then somebody could see through
    /// it what others keep to themselves.
    pub family: Option<&'a Home>,
    /// The house that it can switch things in. Nothing in a chat with guests.
    pub house: Option<&'a Plugins>,
    /// Who may know what the program itself says. Those who have it, if it is kept there. An answer in somebody's own
    /// conversation can hold something private although it works with the database of the home.
    pub knows: Audience,
    /// Where else this person has a program with its name, if it shows [everything](Brings::everything). It can only read
    /// there. What somebody does with something from there is up to the program that it belongs to.
    pub elsewhere: &'a [Elsewhere],
    /// What it can do with the app, for whoever looks. Nothing where nobody in particular does, or somebody from another home.
    pub uses: Option<&'a dyn Uses>,
}

/// Another database with a program of the same name.
pub struct Elsewhere {
    pub audience: Audience,
    /// Who has it, in words for people.
    pub name: String,
    pub home: Home,
    /// The program there.
    pub code: String,
}

impl<'a> Reach<'a> {
    /// What a program gets to that is kept in `own`, the database of this audience.
    pub fn new(audience: Audience, own: &'a Home, family: &'a Home, house: Option<&'a Plugins>) -> Self {
        let family = (audience != Audience::Home).then_some(family);
        Self { audience, own, family, house, knows: audience, elsewhere: &[], uses: None }
    }
}

/// Who looks, and from where.
#[derive(Clone)]
pub struct Viewer {
    pub id: Uuid,
    pub name: String,
    pub zone: TimeZone,
}

/// A thing that a program adds something to, inside of a page of the apps.
#[derive(Debug, Clone, PartialEq)]
pub struct On {
    /// The page, or the place in it.
    pub spot: String,
    /// What the program gets: `id`, `kind`, `name`, `day` and `place`, which says in which database it is.
    pub thing: Value,
}

pub enum Task {
    Look,
    /// Looks at what it adds there, after doing something if there is something to do.
    Add(On, Option<Doing>),
    /// Puts things right in the background.
    Rule,
    Glance,
    /// What it puts into the calendar from the first to the last day, both included.
    Calendar(Date, Date),
    /// What it points out to whoever looks.
    Notices,
    /// Which widgets it has.
    Widgets,
    /// Looks at one of them, after doing something if there is something to do.
    Widget(String, Option<Doing>),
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
    /// What it adds to things of the home, with words for what that is, for each of `looks`. Only for [`Task::Try`].
    pub additions: Vec<Vec<(String, Look)>>,
    pub offers: Vec<Offered>,
    /// What is on its widgets, by their names. Only for [`Task::Try`].
    pub on_widgets: Vec<(String, Look)>,
    /// Everything the program is for. Only for [`Task::Try`].
    pub brings: Brings,
    /// Whether [`Task::Rule`] had anything to put right.
    pub has_changed: bool,
    /// What that was, in its own words.
    pub said: Option<String>,
    /// The tables that it used, if somebody wanted to know that.
    pub used: BTreeSet<String>,
    /// Whether something in `looks` asks before it shares anything, see [`hub_protocol::screens::Shares`].
    pub asks: bool,
}

/// A program that runs into the limits may be fine, and only the computer was busy.
pub(crate) fn trouble(problem: String) -> ScreenError {
    let is_slow = problem == TOO_LONG || problem.contains("statement timeout");
    if is_slow { ScreenError::Slow(problem) } else { ScreenError::Broken(problem) }
}

/// Runs it once.
pub async fn run(
    reach: Reach<'_>,
    code: &str,
    viewer: &Viewer,
    state: Map<String, Value>,
    task: Task,
) -> std::result::Result<Result, ScreenError> {
    go(reach, code, viewer, state, task, false).await
}

/// Runs it once, and has PostgreSQL say which tables it used. That is so whatever the program looks like: it can put the
/// name of a table together from pieces, or have a function read it.
pub async fn run_watched(
    reach: Reach<'_>,
    code: &str,
    viewer: &Viewer,
    state: Map<String, Value>,
    task: Task,
) -> std::result::Result<Result, ScreenError> {
    go(reach, code, viewer, state, task, true).await
}

async fn go(
    reach: Reach<'_>,
    code: &str,
    viewer: &Viewer,
    state: Map<String, Value>,
    task: Task,
    watched: bool,
) -> std::result::Result<Result, ScreenError> {
    let about = about(viewer, reach, &state);
    let task = Arc::new(task);
    let mut tries = 0;
    loop {
        tries += 1;
        match once(reach, code, &about, &viewer.zone, &task, watched).await {
            Err(Failure::Home(problem)) if problem.can_go_again() && tries < TRIES => {}
            // It does the same with what is there now.
            Err(Failure::Overtaken) if tries < TRIES => {}
            Err(Failure::Overtaken) => return Err(ScreenError::Refused(OVERTAKEN.into())),
            Err(Failure::Home(problem)) => {
                let is_away = problem.can_go_again();
                return Err(match problem {
                    // Nothing is wrong with the program.
                    Trouble::Home(error) => ScreenError::Home(error),
                    Trouble::Database(error) if is_away => ScreenError::Database(error),
                    other => trouble(other.to_string()),
                });
            }
            Err(Failure::Refused(words)) => return Err(ScreenError::Refused(words)),
            Err(Failure::Program(problem)) => return Err(trouble(problem)),
            Ok(Seen { refused: Some(words), .. }) => return Err(ScreenError::Refused(words)),
            Ok(Seen { unshown: Some(problem), .. }) => {
                return Err(match trouble(problem) {
                    ScreenError::Broken(problem) => ScreenError::Unshown(problem),
                    slow => slow,
                });
            }
            Ok(Seen { question: Some(question), .. }) => {
                let look = Look { state: state.clone(), asks: Some(question), ..Look::default() };
                return Ok(Result { looks: vec![look], ..Result::default() });
            }
            Ok(seen) => {
                let has_used = seen.has_used;
                let mut ran = check::read(seen, matches!(*task, Task::Try(_)))?;
                if has_used {
                    // It was drawn before the app did anything.
                    let state = ran.looks.first().map(|look| look.state.clone()).unwrap_or_default();
                    let now = Box::pin(go(reach, code, viewer, state, task.only_looks(), watched)).await;
                    if let Ok(mut now) = now {
                        for (now, then) in now.looks.iter_mut().zip(&mut ran.looks) {
                            now.say = then.say.take();
                        }
                        now.used.append(&mut ran.used);
                        ran = now;
                    }
                }
                return Ok(ran);
            }
        }
    }
}

pub(crate) enum Failure {
    /// The database was not there.
    Home(Trouble),
    /// Something is wrong with the program, in words for whoever wrote it.
    Program(String),
    /// Words for people.
    Refused(String),
    /// Somebody has changed the same in the meantime, so nothing has happened.
    Overtaken,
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
    /// Somebody has to say yes to this first, so nothing has happened.
    pub question: Option<Question>,
    /// What it looks like once somebody has picked something. It only has to work.
    pub behind: Vec<Value>,
    /// Events, photos and files that it shows and that are not there.
    pub missing: Vec<Uuid>,
    /// What the apps would leave out of its designs.
    pub doubts: Vec<String>,
    /// What it adds to things of the home, for each of `looks`.
    pub additions: Vec<Vec<(String, Value)>>,
    pub offers: Option<Value>,
    pub on_widgets: Vec<(String, Value)>,
    pub brings: Brings,
    pub has_changed: bool,
    /// What somebody did went well, but showing how things are after it did not. Then nothing is kept of it.
    pub unshown: Option<String>,
    pub used: BTreeSet<String>,
    pub asks: bool,
    /// The app has done something for it, see [`Uses::go`].
    pub has_used: bool,
}

impl Task {
    /// What somebody looks at after this, without doing it again.
    fn only_looks(&self) -> Self {
        match self {
            Self::Add(on, _) => Self::Add(on.clone(), None),
            Self::Widget(id, _) => Self::Widget(id.clone(), None),
            _ => Self::Look,
        }
    }

    fn changes(&self) -> bool {
        matches!(self, Self::Act(_) | Self::Try(_) | Self::Rule | Self::Add(_, Some(_)) | Self::Widget(_, Some(_)))
    }

    /// What somebody does with an element in the program and not with the program itself.
    fn with_element(&self) -> Option<(&Doing, &OfElement)> {
        let (Self::Act(doing) | Self::Add(_, Some(doing)) | Self::Widget(_, Some(doing))) = self else { return None };
        Some((doing, doing.of.as_ref()?))
    }
}

async fn once(
    reach: Reach<'_>,
    code: &str,
    about: &Value,
    zone: &TimeZone,
    task: &Arc<Task>,
    watched: bool,
) -> std::result::Result<Seen, Failure> {
    let (changes, is_trial) = (task.changes(), matches!(**task, Task::Try(_)));
    let clocks = zone.iana_name().unwrap_or("UTC");
    let own_room = reach.own.room().await?;
    let mut own = open(&own_room, clocks).await?;
    let family_room = match reach.family {
        Some(home) => Some(home.room().await?),
        None => None,
    };
    let mut family = match &family_room {
        Some(room) => Some(open(room, clocks).await?),
        None => None,
    };
    let others = reach.elsewhere.iter().filter(|one| one.audience != Audience::Home);
    let mut others = try_join_all(others.map(|one| open(&one.home, clocks))).await?;
    let mut own_tx = own.begin_with(if changes { "begin" } else { "begin read only" }).await?;
    // Only an element of the family can change something there, from anywhere.
    let can_change_family = task.with_element().is_some();
    let mut family_tx = match &mut family {
        Some(family) => Some(family.begin_with(if can_change_family { "begin" } else { "begin read only" }).await?),
        None => None,
    };
    let mut others_tx = Vec::new();
    for other in &mut others {
        others_tx.push(other.begin_with("begin read only").await?);
    }
    let begun = if changes { Some(own_room.begins(&mut own_tx).await?) } else { None };
    let family_begun = match (&mut family_tx, &family_room) {
        (Some(tx), Some(room)) if can_change_family => Some(room.begins(tx).await?),
        _ => None,
    };
    let mut before = Vec::new();
    if watched {
        before.push(touched(&mut own_tx).await?);
        if let Some(family) = family_tx.as_deref_mut() {
            before.push(touched(family).await?);
        }
    }
    let mut links = Links::new(&mut own_tx, family_tx.as_deref_mut(), reach, changes);
    let others = reach.elsewhere.iter().enumerate().filter(|(_, one)| one.audience != Audience::Home);
    links.is_trial = is_trial;
    links.elsewhere = others.map(|(index, _)| index).zip(others_tx.iter_mut().map(|other| &mut **other)).collect();
    let mut seen = match serve(&mut links, reach, code, about, zone, task).await {
        // Whatever it could not look up is no mistake of the program, so it is no reason to go back to an earlier one.
        Err(Failure::Program(_)) if !is_trial && links.unanswered.is_some() => {
            return Err(Failure::Refused(links.unanswered.unwrap_or_default()));
        }
        seen => seen?,
    };
    let (orders, asked) = (links.orders, links.asked);
    let used_by = std::iter::once(&mut *own_tx).chain(family_tx.as_deref_mut());
    for (connection, before) in used_by.zip(&before) {
        seen.used.extend(used(connection, before).await?);
    }
    let is_through = seen.refused.is_none() && seen.unshown.is_none();
    if let Some(uses) = reach.uses.filter(|_| is_through && !asked.is_empty()) {
        let question = uses.question(&asked).await;
        if is_trial {
            question.map_err(Failure::Program)?;
        } else if let Some(question) = question.map_err(Failure::Refused)? {
            return Ok(Seen { question: Some(question), ..Seen::default() });
        }
    }
    if changes && !is_trial && is_through {
        let can_go_again = orders.is_empty() && asked.is_empty();
        // First, because if a door is blocked nothing else should look as if it were open.
        for (device, command) in orders {
            let Some(house) = reach.house else { continue };
            house.use_device(device, command, false).await.map_err(|error| Failure::Refused(error.to_string()))?;
        }
        for asked in &asked {
            let Some(uses) = reach.uses else { continue };
            uses.go(asked).await.map_err(|problem| match seen.has_used {
                true => Failure::Refused(format!("Part of this is done already. {problem}")),
                false => Failure::Refused(problem),
            })?;
            seen.has_used = true;
            // Somebody who has pressed something wants to know that it is done.
            seen.said.get_or_insert_with(|| "Done".into());
        }
        if let Some(begun) = begun {
            match own_room.keeps(own_tx, begun).await? {
                Kept::Yes => {}
                Kept::No if can_go_again => return Err(Failure::Overtaken),
                Kept::No => return Err(Failure::Refused(OVERTAKEN.into())),
                Kept::Refused(why) => return Err(Failure::Refused(why)),
            }
        }
        if let (Some(tx), Some(room), Some(begun)) = (family_tx, &family_room, family_begun) {
            match room.keeps(tx, begun).await? {
                Kept::Yes => {}
                // Not again, because then the first part would happen twice.
                Kept::No => return Err(Failure::Refused(OVERTAKEN.into())),
                Kept::Refused(why) => return Err(Failure::Refused(why)),
            }
        }
    }
    Ok(seen)
}

/// Whether a program still works for whoever uses this connection to its database, with all that they have changed and not
/// finished yet. Leaves everything as it was. The error says what is wrong.
pub(crate) async fn still_works(
    connection: &mut PgConnection,
    reach: Reach<'_>,
    code: &str,
    viewer: &Viewer,
) -> std::result::Result<(), ScreenError> {
    let away = |trouble: Trouble| ScreenError::Slow(trouble.to_string());
    let mut family = match reach.family {
        Some(home) => Some(open(home, viewer.zone.iana_name().unwrap_or("UTC")).await.map_err(away)?),
        None => None,
    };
    let mut family_tx = match &mut family {
        Some(family) => Some(family.begin_with("begin read only").await?),
        None => None,
    };
    let mut attempt = connection.begin().await?;
    let task = Arc::new(Task::Try(vec![]));
    let about = about(viewer, reach, &Map::new());
    let mut links = Links::new(&mut attempt, family_tx.as_deref_mut(), reach, true);
    let answer = serve(&mut links, reach, code, &about, &viewer.zone, &task).await;
    attempt.rollback().await?;
    match answer {
        Ok(seen) => check::read(seen, false).map(drop),
        // Something outside of the database did not answer.
        Err(Failure::Refused(_) | Failure::Overtaken) => Ok(()),
        Err(Failure::Program(problem)) => Err(trouble(problem)),
        Err(Failure::Home(Trouble::Database(error))) => Err(ScreenError::Database(error)),
        Err(Failure::Home(problem)) => Err(trouble(problem.to_string())),
    }
}

/// What the program knows from the start.
fn about(viewer: &Viewer, reach: Reach<'_>, state: &Map<String, Value>) -> Value {
    let (now, audience) = (Timestamp::now(), reach.audience);
    let everywhere = reach.elsewhere.iter().enumerate().map(|(index, one)| {
        // It has the database of the family anyway.
        let place = if one.audience == Audience::Home { "family".into() } else { format!("{ELSEWHERE}{index}") };
        json!({ "at": one.audience, "audience": whose(one.audience), "name": one.name, "place": place })
    });
    json!({
        // A rule for everyone runs for nobody in particular. Somebody from another home has a name, but is nobody here.
        "me": (!viewer.name.is_empty())
            .then(|| json!({ "id": (!viewer.id.is_nil()).then_some(viewer.id), "name": viewer.name })),
        "today": now.to_zoned_datetime(viewer.zone.clone()).date().to_string(),
        "zone": viewer.zone.iana_name().unwrap_or("UTC"),
        "now": now.to_string(),
        "shared": audience == Audience::Home,
        "audience": whose(audience),
        "everywhere": everywhere.collect::<Vec<_>>(),
        "state": state,
    })
}

/// How a program calls those that it is for.
pub(crate) fn whose(audience: Audience) -> &'static str {
    match audience {
        Audience::Home => "home",
        Audience::Circle(_) => "group",
        Audience::Private => "private",
    }
}

/// What programs get to while somebody looks or does something, which is one transaction in each database.
pub(crate) struct Links<'c> {
    pub own: &'c mut PgConnection,
    pub family: Option<&'c mut PgConnection>,
    house: Option<&'c Plugins>,
    uses: Option<&'c dyn Uses>,
    /// Who has the program that runs now, or the element, see [`Asked::by`].
    pub written_by: Audience,
    /// Whether devices and the app can be asked for something.
    changes: bool,
    /// What devices are to do in the end.
    orders: Vec<(Uuid, Command)>,
    /// What is to be done with the app in the end.
    asked: Vec<Asked>,
    /// Why something could not be looked up.
    unanswered: Option<String>,
    /// Whether `own` is what everybody at home sees, although not everybody may know what the program says.
    is_own_known: bool,
    /// The ids that the program has read where everybody at home could, unless everybody knows all of it anyway.
    pub known_at_home: HashSet<Uuid>,
    /// The same for what elements have read there.
    pub seen_at_home: HashSet<Uuid>,
    /// The databases of groups in [`Reach::elsewhere`], by their place there.
    elsewhere: HashMap<usize, &'c mut PgConnection>,
    /// Whose words a private program has read, and which ones. Only if it shows everything.
    texts: HashMap<Audience, HashSet<String>>,
    /// Who the others are.
    others: &'c [Elsewhere],
    /// Elements are drawn, which changes nothing.
    drawing: Option<Drawing>,
    /// Whether the assistant tries it out, and wants to hear of everything that is wrong.
    is_trial: bool,
}

/// What elements read. Many of the same kind often want the same.
#[derive(Default)]
struct Drawing {
    known: HashMap<(bool, String), String>,
    /// Whether the own database and that of the family know that nothing changes now.
    has_begun: [bool; 2],
}

/// Nothing changes from here on, and a query that fails takes nothing else with it.
const DRAWS: &str = "savepoint drawing; set transaction read only";
const DRAWS_AGAIN: &str = "rollback to savepoint drawing; set transaction read only";
const HAS_DRAWN: &str = "release savepoint drawing";

/// How the hub itself says from the thread of a program that an element is drawn. Programs have no way to say it.
const DRAWING: &str = "drawing";

/// How a program asks for something of the app. Who has the element that asks follows after a colon, if it is one.
pub(crate) const USES: &str = "use";

/// What a program has read where it has read nothing.
static NOTHING: LazyLock<HashSet<String>> = LazyLock::new(HashSet::new);

/// How the places in [`Reach::elsewhere`] begin that need a connection of their own. A number follows.
const ELSEWHERE: &str = "elsewhere:";

impl<'c> Links<'c> {
    fn new(own: &'c mut PgConnection, family: Option<&'c mut PgConnection>, reach: Reach<'c>, changes: bool) -> Self {
        Self {
            own,
            family,
            house: reach.house,
            uses: reach.uses,
            written_by: reach.knows,
            changes,
            orders: vec![],
            asked: vec![],
            unanswered: None,
            is_own_known: reach.audience == Audience::Home && reach.knows != Audience::Home,
            known_at_home: HashSet::new(),
            seen_at_home: HashSet::new(),
            elsewhere: HashMap::new(),
            texts: HashMap::new(),
            others: reach.elsewhere,
            drawing: None,
            is_trial: false,
        }
    }

    /// Runs a program on a thread of its own and answers its queries.
    pub async fn run<T: Send + 'static>(
        &mut self,
        program: impl FnOnce(Ask) -> T + Send + 'static,
    ) -> std::result::Result<T, Failure> {
        let (queries, mut incoming) = mpsc::unbounded_channel::<Query>();
        // Tells the thread to give up when nobody waits for it any more.
        let abandoned = Arc::new(AtomicBool::new(false));
        let _abandon = SetOnDrop(abandoned.clone());
        let mut program = tokio::task::spawn_blocking(move || program(Ask { queries, abandoned }));
        let mut lost = None;
        let result = loop {
            tokio::select! {
                Some(query) = incoming.recv() => {
                    let answer = self.answer(&query).await.map_err(|trouble| {
                        let words = trouble.to_string();
                        if trouble.can_go_again() {
                            lost = Some(trouble);
                        }
                        words
                    });
                    let _ = query.reply.send(answer);
                }
                result = &mut program => break result,
            }
        };
        match lost {
            Some(trouble) => Err(Failure::Home(trouble)),
            None => result.map_err(|error| Failure::Program(error.to_string())),
        }
    }

    async fn answer(&mut self, query: &Query) -> std::result::Result<String, Trouble> {
        if query.place == "device" {
            if !self.changes || self.drawing.is_some() {
                return Err(Trouble::Other("A screen can only use devices inside an action or a rule".into()));
            }
            self.orders.push(order(self.house, &query.input).await.map_err(Trouble::Other)?);
            return Ok("null".into());
        }
        if let Some(place) = query.place.strip_prefix(USES) {
            return self.use_app(place, &query.input).await.map_err(Trouble::Other);
        }
        if query.place == DRAWING {
            match &*query.input {
                "begins" => self.begin_drawing(),
                _ => self.end_drawing().await?,
            }
            return Ok("null".into());
        }
        if let Some(index) = query.place.strip_prefix(ELSEWHERE) {
            let index = index.parse().unwrap_or(usize::MAX);
            let (Some(connection), Some(other)) = (self.elsewhere.get_mut(&index), self.others.get(index)) else {
                return Err(Trouble::Other("There is no such place".into()));
            };
            let rows = Value::Array(answer(connection, &query.input).await?);
            texts_in(&rows, self.texts.entry(other.audience).or_default());
            return Ok(rows.to_string());
        }
        // What everyone sees is all there is for a screen that they share. It may have been private before.
        let is_own = matches!(&*query.place, "own" | "changes") || self.family.is_none();
        let connection = match self.family.as_deref_mut() {
            Some(family) if !is_own => family,
            _ => &mut *self.own,
        };
        if query.place == "changes" {
            return changed_rows(connection).await;
        }
        let Some(drawing) = &mut self.drawing else {
            let rows = answer(connection, &query.input).await?;
            if !is_own || self.is_own_known {
                ids(&rows, &mut self.known_at_home);
            }
            let rows = Value::Array(rows);
            if !is_own && !self.others.is_empty() {
                texts_in(&rows, self.texts.entry(Audience::Home).or_default());
            }
            return Ok(rows.to_string());
        };
        let asks = (is_own, query.input.clone());
        if let Some(rows) = drawing.known.get(&asks) {
            return Ok(rows.clone());
        }
        let has_begun = &mut drawing.has_begun[usize::from(!is_own)];
        if !std::mem::replace(has_begun, true) {
            sqlx::raw_sql(DRAWS).execute(&mut *connection).await?;
        }
        match answer(connection, &query.input).await {
            Ok(rows) => {
                if !is_own || self.is_own_known {
                    ids(&rows, &mut self.seen_at_home);
                }
                let rows = Value::Array(rows).to_string();
                drawing.known.insert(asks, rows.clone());
                Ok(rows)
            }
            Err(trouble) => {
                if !trouble.can_go_again() {
                    sqlx::raw_sql(DRAWS_AGAIN).execute(connection).await?;
                }
                Err(trouble)
            }
        }
    }

    /// Looks something up in the app, or notes what is to be done with it. `place` says who has the element that asks, if it
    /// is one.
    async fn use_app(&mut self, place: &str, input: &str) -> std::result::Result<String, String> {
        #[derive(Deserialize)]
        struct Using {
            /// Whether it is in an action. Everywhere else a program only says what a press will do.
            now: bool,
            #[serde(flatten)]
            what: Use,
        }
        const NOBODY: &str = "use(…) only works where somebody looks, on a page or in an answer, and not in a rule, a glance or \
                              the calendar";
        let Using { now, what } = serde_json::from_str(input).map_err(|error| format!("use: {error}"))?;
        let by = place.trim_start_matches(':').parse().unwrap_or(self.written_by);
        let uses = self.uses.ok_or(NOBODY)?;
        let key = (false, format!("{USES}{place}{input}"));
        if let Some(answer) = self.drawing.as_ref().and_then(|drawing| drawing.known.get(&key)) {
            return Ok(answer.clone());
        }
        let asked = Asked { by, what };
        let found = uses.look(&asked).await.inspect_err(|problem| self.unanswered = Some(problem.clone()))?;
        let said = match found {
            Found::Answer(answer) => json!({ "answer": answer }),
            Found::Nothing(problem) if self.is_trial || now => {
                self.unanswered = Some(problem.clone());
                return Err(problem);
            }
            // It can be back tomorrow, such as a service that somebody has to sign in to again, and the rest still works.
            Found::Nothing(_) | Found::Changes if !now => json!({ "changes": true }),
            Found::Nothing(_) | Found::Changes if !self.changes || self.drawing.is_some() => return Err(NOBODY.into()),
            Found::Nothing(_) | Found::Changes => {
                self.asked.push(asked);
                json!({})
            }
        };
        let said = said.to_string();
        if let Some(drawing) = &mut self.drawing {
            drawing.known.insert(key, said.clone());
        }
        Ok(said)
    }

    /// Until [`Self::end_drawing`], nothing can change, whatever runs.
    pub fn begin_drawing(&mut self) {
        self.drawing = Some(Drawing::default());
    }

    pub async fn end_drawing(&mut self) -> std::result::Result<(), Trouble> {
        let Some(Drawing { has_begun: [own, family], .. }) = self.drawing.take() else { return Ok(()) };
        if own {
            sqlx::raw_sql(HAS_DRAWN).execute(&mut *self.own).await?;
        }
        if let Some(connection) = self.family.as_deref_mut().filter(|_| family) {
            sqlx::raw_sql(HAS_DRAWN).execute(connection).await?;
        }
        Ok(())
    }

    /// From here on the family can only be read. PostgreSQL does not let anybody take that back.
    pub async fn close_family(&mut self) -> std::result::Result<(), Trouble> {
        if let Some(family) = self.family.as_deref_mut() {
            sqlx::raw_sql("set transaction read only").execute(family).await?;
        }
        Ok(())
    }
}

/// Takes apart what somebody wants to buy or to pack. Without a text, it tells which words it knows.
fn things(input: &str) -> std::result::Result<String, String> {
    #[derive(serde::Deserialize)]
    struct Ask {
        text: Option<String>,
        words: Vec<String>,
    }
    let Ask { text, words } = serde_json::from_str(input).map_err(|error| error.to_string())?;
    let found = text.map_or_else(hub_dates::task::words_to_buy, |text| hub_dates::task::things(&text, &words));
    Ok(json!(found).to_string())
}

/// How a program on its thread asks for something, and waits for the answer.
#[derive(Clone)]
pub(crate) struct Ask {
    queries: mpsc::UnboundedSender<Query>,
    abandoned: Arc<AtomicBool>,
}

impl Ask {
    pub fn for_program(&self, place: String, input: String) -> std::result::Result<String, String> {
        // Nobody has to be asked for these.
        match &*place {
            "dates" => return dates::answer(&input),
            "things" => return things(&input),
            _ => {}
        }
        let (reply, answer) = oneshot::channel();
        let sent = self.queries.send(Query { place, input, reply });
        sent.ok().and_then(|()| answer.blocking_recv().ok()).unwrap_or_else(|| Err("It was stopped".into()))
    }

    /// For tests without a database.
    #[cfg(test)]
    pub fn answered_by(answer: impl Fn(&str, &str) -> std::result::Result<String, String> + Send + 'static) -> Self {
        let (queries, mut incoming) = mpsc::unbounded_channel::<Query>();
        std::thread::spawn(move || {
            while let Some(query) = incoming.blocking_recv() {
                let _ = query.reply.send(answer(&query.place, &query.input));
            }
        });
        Self { queries, abandoned: Arc::default() }
    }

    /// Nothing can change while this runs.
    fn while_drawing<T>(&self, draw: impl FnOnce() -> T) -> std::result::Result<T, String> {
        self.for_program(DRAWING.into(), "begins".into())?;
        let drawn = draw();
        self.for_program(DRAWING.into(), "ends".into())?;
        Ok(drawn)
    }

    pub fn is_wanted(&self) -> bool {
        !self.abandoned.load(Ordering::Relaxed)
    }
}

/// The ids in these rows.
fn ids(rows: &[Value], found: &mut HashSet<Uuid>) {
    let columns = rows.iter().filter_map(Value::as_object).flat_map(Map::values);
    // Others are never written like this, and most columns hold something else.
    found.extend(
        columns.filter_map(Value::as_str).filter(|text| text.len() == 36).filter_map(|id| id.parse::<Uuid>().ok()),
    );
}

/// Runs the program and everything that is in it.
async fn serve(
    links: &mut Links<'_>,
    reach: Reach<'_>,
    code: &str,
    about: &Value,
    zone: &TimeZone,
    task: &Arc<Task>,
) -> std::result::Result<Seen, Failure> {
    let mut about = about.clone();
    let mut acted = None;
    if let Some((doing, of)) = task.with_element() {
        let answer = elements::act(links, reach, code, &mut about, doing, of).await?;
        if answer.refused.is_some() {
            return Ok(Seen { refused: answer.refused, ..Seen::default() });
        }
        acted = Some(answer);
    }
    let mut samples = Vec::new();
    if matches!(**task, Task::Try(_)) {
        samples = things_to_try(&mut *links.own, if links.family.is_some() { "private" } else { "home" }).await?;
        if let Some(family) = links.family.as_deref_mut() {
            samples.extend(things_to_try(family, "home").await?);
        }
    }
    let (program, told, given) = (code.to_owned(), about.to_string(), task.clone());
    let run = links.run(move |ask| execute(&program, &told, &given, &samples, acted, ask));
    let mut seen = run.await?.map_err(Failure::Program)?;
    let is_trial = matches!(**task, Task::Try(_));
    let added = seen.additions.iter_mut().flatten().chain(&mut seen.on_widgets).map(|(_, look)| look);
    let mut looks: Vec<_> = seen.looks.iter_mut().chain(&mut seen.behind).chain(added).collect();
    let dressed = elements::dress(&mut looks, links, reach, &about, zone, is_trial).await?;
    (seen.doubts, seen.asks) = dressed.map(|dressed| (dressed.doubts, dressed.asks)).map_err(Failure::Program)?;
    let texts = |audience| links.texts.get(&audience).unwrap_or(&NOTHING);
    let there = reach.elsewhere.iter().map(|one| (one.audience, There { code: &one.code, texts: texts(one.audience) }));
    let there = there.collect();
    let viewer = about["me"]["id"].as_str().unwrap_or_default();
    for look in &mut seen.looks {
        ask_before_telling(&mut look["parts"], &there, viewer).map_err(Failure::Program)?;
    }
    if is_trial {
        let mut waits_for = seen.brings.rules.as_ref().map(|rules| rules.when.clone()).unwrap_or_default();
        for connection in std::iter::once(&mut *links.own).chain(links.family.as_deref_mut()) {
            if waits_for.is_empty() {
                break;
            }
            let query = "select tablename::text from pg_tables where schemaname = 'public' and tablename = any($1)";
            let there: Vec<String> = sqlx::query_scalar(query).bind(&waits_for).fetch_all(connection).await?;
            waits_for.retain(|table| !there.contains(table));
        }
        if let Some(table) = waits_for.first() {
            return Err(Failure::Program(format!("rules: there is no table called “{table}” to wait for")));
        }
        let mut things = Vec::new();
        let added = seen.additions.iter().flatten().chain(&seen.on_widgets).map(|(_, look)| look);
        seen.looks.iter().chain(&seen.behind).chain(added).for_each(|look| referred_to(&look["parts"], &mut things));
        for connection in std::iter::once(&mut *links.own).chain(links.family.as_deref_mut()) {
            if things.is_empty() {
                break;
            }
            // The AI can reshape these databases, and then this cannot tell.
            let there = sqlx::query_scalar("select id from entities where id = any($1)").bind(&things);
            let Ok(there) = there.fetch_all(&mut *connection).await else { return Ok(seen) };
            things.retain(|id: &Uuid| !there.contains(id));
            let has_automations = sqlx::query_scalar("select to_regclass('house_automations') is not null");
            if !things.is_empty() && has_automations.fetch_one(&mut *connection).await? {
                let there = sqlx::query_scalar("select automation from house_automations where automation = any($1)");
                let there: Vec<Uuid> = there.bind(&things).fetch_all(connection).await?;
                things.retain(|id| !there.contains(id));
            }
        }
        seen.missing = things;
    }
    Ok(seen)
}

/// A few of the newest things of every kind that a program can add something to.
async fn things_to_try(connection: &mut PgConnection, place: &str) -> std::result::Result<Vec<On>, Trouble> {
    const SOME: &str = "select id, name from entities where kind = $1 order by id desc limit 2";
    let mut found = Vec::new();
    for spot in SPOTS {
        let things: Vec<(Uuid, String)> = sqlx::query_as(SOME).bind(spot.kind).fetch_all(&mut *connection).await?;
        found.extend(things.into_iter().map(|(id, name)| On {
            spot: spot.id.into(),
            thing: json!({ "id": id, "kind": spot.kind, "name": name, "day": null, "place": place }),
        }));
    }
    Ok(found)
}

/// What this connection has done with each table so far.
struct Touched {
    /// How often it has looked at it. PostgreSQL counts on until it has written down what was before.
    looks: HashMap<Oid, i64>,
    /// The tables with a lock, which stays until the end of the transaction.
    locked: Vec<Oid>,
}

async fn touched(connection: &mut PgConnection) -> std::result::Result<Touched, Trouble> {
    const LOOKS: &str = "
        select relid, coalesce(seq_scan, 0) + coalesce(idx_scan, 0) from pg_stat_xact_user_tables
        where seq_scan > 0 or idx_scan > 0";
    const LOCKED: &str = "
        select distinct relation from pg_locks
        where pid = pg_backend_pid() and locktype = 'relation' and relation is not null";
    let looks = sqlx::query_as(LOOKS).fetch_all(&mut *connection).await?.into_iter().collect();
    Ok(Touched { looks, locked: sqlx::query_scalar(LOCKED).fetch_all(connection).await? })
}

/// The tables that were used since then. What went wrong and was taken back leaves no lock, but still counts as a look.
async fn used(connection: &mut PgConnection, before: &Touched) -> std::result::Result<BTreeSet<String>, Trouble> {
    // Those of PostgreSQL itself at the end say how tables look, and not what is in them. This query needs some. And the
    // hub writes down for a moment which rows change.
    const USED: &str = "
        select distinct case when c.relnamespace <> 'public'::regnamespace then c.oid::regclass::text
            else coalesce(root.relname, c.relname)::text end
        from pg_class c left join pg_class root on root.oid = pg_partition_root(c.oid)
        where c.relkind in ('r', 'p', 'f', 'm') and c.oid = any($1) and c.relnamespace not in ('pg_toast'::regnamespace, pg_my_temp_schema())
        and not (c.relnamespace = 'pg_catalog'::regnamespace and c.relname in (
            'pg_class', 'pg_namespace', 'pg_index', 'pg_attribute', 'pg_type', 'pg_enum', 'pg_range', 'pg_database'))";
    let now = touched(connection).await?;
    let looked = now.looks.iter().filter(|(table, looks)| before.looks.get(table) != Some(looks)).map(|(it, _)| *it);
    let locked = now.locked.iter().filter(|table| !before.locked.contains(table)).copied();
    Ok(sqlx::query_scalar(USED)
        .bind(Vec::from_iter(looked.chain(locked)))
        .fetch_all(connection)
        .await?
        .into_iter()
        .collect())
}

/// How many rows were written since the beginning of the transaction. A question to the assistant puts nothing right yet.
async fn changed_rows(connection: &mut PgConnection) -> std::result::Result<String, Trouble> {
    const COUNT: &str =
        "select coalesce(sum(n_tup_ins + n_tup_upd + n_tup_del), 0)::bigint from pg_stat_xact_user_tables
         where (schemaname, relname) <> ('public', 'judgments')";
    let count: i64 = sqlx::query_scalar(COUNT).fetch_one(connection).await?;
    Ok(count.to_string())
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

/// The events, photos, files, devices and automations that are shown by their ids.
fn referred_to(shown: &Value, found: &mut Vec<Uuid>) {
    let id = |value: &Value| value.as_str().and_then(|id| id.parse::<Uuid>().ok());
    match shown {
        Value::Array(all) => all.iter().for_each(|inside| referred_to(inside, found)),
        Value::Object(part) => {
            match part.get("part").and_then(Value::as_str) {
                Some("event" | "automation") => found.extend(part.get("id").and_then(id)),
                Some("photos" | "files" | "devices") => {
                    found.extend(part.get("ids").and_then(Value::as_array).into_iter().flatten().filter_map(id))
                }
                _ => {}
            }
            found.extend(part.get("photo").and_then(|photo| photo.get("id")).and_then(id));
            let inside = ["parts", "inside", "part"].into_iter().filter_map(|name| part.get(name));
            inside.for_each(|inside| referred_to(inside, found));
        }
        _ => {}
    }
}

pub(crate) async fn open(home: &Home, zone: &str) -> std::result::Result<HomeConnection, Trouble> {
    let mut connection = sql::connect(home, LONGEST_STATEMENT, zone).await?;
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

async fn answer(connection: &mut PgConnection, input: &str) -> std::result::Result<Vec<Value>, Trouble> {
    let template: Template = serde_json::from_str(input).map_err(|error| Trouble::Other(error.to_string()))?;
    let statement = compose(&template.strings, &template.values).map_err(Trouble::Other)?;
    let statement = statement.trim().trim_end_matches(';');
    if !sql::starts_with(statement, &["select", "with", "values", "insert", "update", "delete", "merge"]) {
        return Err(Trouble::Other(
            "A screen can only select, insert, update and delete. Make tables with change_data before".into(),
        ));
    }
    Ok(sql::execute(connection, statement, MOST_ROWS).await?.rows)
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
    samples: &[On],
    acted: Option<Answer>,
    ask: Ask,
) -> std::result::Result<Seen, String> {
    let runtime = Runtime::new().map_err(|error| error.to_string())?;
    runtime.set_memory_limit(MEMORY);
    runtime.set_max_stack_size(512 * 1024);
    let (started, waits) = (Instant::now(), ask.clone());
    runtime.set_interrupt_handler(Some(Box::new(move || started.elapsed() > LONGEST || !waits.is_wanted())));
    let context = Context::full(&runtime).map_err(|error| error.to_string())?;
    let result =
        context.with(|ctx| start(&ctx, code, about, task, samples, acted, ask).catch(&ctx).map_err(|e| e.to_string()));
    match result {
        Err(_) if started.elapsed() > LONGEST => Err(TOO_LONG.into()),
        other => other,
    }
}

fn start<'js>(
    ctx: &Ctx<'js>,
    code: &str,
    about: &str,
    task: &Task,
    samples: &[On],
    acted: Option<Answer>,
    ask: Ask,
) -> rquickjs::Result<Seen> {
    let is_element = is_element(code);
    let hub = ask.clone();
    let call = move |ctx: Ctx<'js>, place: String, input: String| -> rquickjs::Result<String> {
        ask.for_program(place, input).map_err(|problem| Exception::throw_message(&ctx, &problem))
    };
    ctx.globals().set("__call", Function::new(ctx.clone(), call)?)?;
    evaluate::<()>(ctx, "hub", include_str!("prelude.js"))?;
    evaluate::<()>(ctx, "hub", include_str!("design.js"))?;
    evaluate::<()>(ctx, "hub", &format!("__hub.begin({about})"))?;
    evaluate::<()>(ctx, "screen", &complete(code))?;

    let no = |problem: &str| Exception::throw_message(ctx, problem);
    let has_page = is_element || evaluate(ctx, "hub", "typeof view === 'function'")?;
    let look = || -> rquickjs::Result<Value> {
        if is_element {
            // An element cannot change anything in a program either, so whoever makes it hears of it.
            let sample = || evaluate::<String>(ctx, "hub", "__hub.sample(draw, example)");
            let seen = hub.while_drawing(sample).map_err(|problem| no(&problem))??;
            return Ok(serde_json::from_str(&seen).unwrap_or_default());
        }
        if !has_page {
            return Ok(json!({ "parts": [], "state": {} }));
        }
        let seen: String = evaluate(ctx, "hub", "__hub.view(view)")?;
        Ok(serde_json::from_str(&seen).unwrap_or_default())
    };
    let act = |doing: &Doing| -> rquickjs::Result<Answer> {
        // An element in it has done that already.
        if let Some(answer) = &acted {
            return Ok(answer.clone());
        }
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
    let add = |on: &On| -> rquickjs::Result<Value> {
        let (spot, thing) = (json!(on.spot), &on.thing);
        let ask = format!("__hub.add(typeof adds === 'undefined' ? null : adds, {spot}, {thing})");
        let seen: String = evaluate(ctx, "hub", &ask)?;
        Ok(serde_json::from_str(&seen).unwrap_or_default())
    };
    let widgets = || -> rquickjs::Result<Option<Value>> {
        let ask =
            "typeof widget === 'function' ? __hub.widgets(typeof widgets === 'function' ? widgets : null) : 'null'";
        let offered: String = evaluate(ctx, "hub", ask)?;
        Ok(serde_json::from_str(&offered).ok().filter(|offered: &Value| !offered.is_null()))
    };
    let widget = |id: &str| -> rquickjs::Result<Value> {
        let seen: String = evaluate(ctx, "hub", &format!("__hub.widget(widget, {})", json!(id)))?;
        Ok(serde_json::from_str(&seen).unwrap_or_default())
    };
    let rule = || -> rquickjs::Result<Option<String>> {
        let said: String = evaluate(ctx, "hub", "__hub.rule(typeof rules === 'undefined' ? null : rules)")?;
        Ok(serde_json::from_str(&said).unwrap_or_default())
    };
    let changed = || evaluate::<f64>(ctx, "hub", "__hub.changes()");
    let mut seen = Seen::default();
    match task {
        Task::Look if !has_page => return Err(no("It has no page of its own")),
        Task::Rule => {
            seen.said = rule()?;
            seen.has_changed = changed()? > 0.;
        }
        Task::Add(on, doing) => {
            if let Some(doing) = doing {
                let answer = act(doing)?;
                (seen.said, seen.refused) = (answer.said, answer.refused);
            }
            if seen.refused.is_none() {
                seen.show(ctx, doing.is_some(), add(on))?;
            }
        }
        Task::Calendar(from, to) => seen.dated = calendar(*from, *to)?,
        Task::Notices => seen.noticed = notices()?,
        Task::Widgets => seen.offers = widgets()?,
        Task::Widget(id, doing) => {
            if let Some(doing) = doing {
                let answer = act(doing)?;
                (seen.said, seen.refused) = (answer.said, answer.refused);
            }
            if seen.refused.is_none() {
                seen.show(ctx, doing.is_some(), widget(id))?;
            }
        }
        Task::Look => seen.looks.push(look()?),
        Task::Glance => {
            let glance: String = evaluate(ctx, "hub", "typeof glance === 'function' ? __hub.glance(glance) : 'null'")?;
            seen.glance = serde_json::from_str(&glance).ok().filter(|glance: &Value| !glance.is_null());
        }
        Task::Act(doing) => {
            let answer = act(doing)?;
            (seen.said, seen.refused) = (answer.said, answer.refused);
            if seen.refused.is_none() {
                seen.show(ctx, true, look())?;
            }
        }
        Task::Try(all) => {
            let brings: String = evaluate(ctx, "hub", BRINGS)?;
            seen.brings = serde_json::from_str(&brings).map_err(|error| no(&format!("rules: {error}")))?;
            makes_sense(&seen.brings).map_err(|problem| no(&problem))?;
            let places = places_of(&seen.brings, samples);
            let added = || -> rquickjs::Result<Vec<(String, Value)>> {
                let one = |(words, on): &(String, On)| match add(on).catch(ctx) {
                    Ok(look) => Ok((words.clone(), look)),
                    Err(error) => Err(no(&format!("What it adds to {words}: {error}"))),
                };
                places.iter().map(one).collect()
            };
            seen.looks.push(look()?);
            seen.additions.push(added()?);
            for Attempt { doing, on } in all {
                let mut doing = doing.clone();
                if let Some(words) = on {
                    let last = seen.additions.last().into_iter().flatten().map(|(_, look)| look);
                    let mut shown = seen.looks.last().into_iter().chain(last);
                    let shown = shown.find_map(|look| passed_on(&look["parts"], &doing.action, words));
                    let Some(with) = shown else {
                        let text = format!("Nothing with “{words}” on the screen offers the action {}", doing.action);
                        return Err(no(&text));
                    };
                    doing.values = std::mem::replace(&mut doing.with, with);
                }
                let answer = act(&doing)?;
                let mut after = look()?;
                after["say"] = json!(answer.said.or(answer.refused));
                seen.looks.push(after);
                seen.additions.push(added()?);
            }
            if seen.brings.rules.is_some() {
                rule()?;
                let once = changed()?;
                rule()?;
                let twice = changed()? - once;
                if twice > 0. {
                    return Err(no(&format!(
                        "rules: running it a second time changed {twice} rows again, so it would never come to an end. \
                         Change only what is not right yet, for example with a where that leaves out what is done"
                    )));
                }
            }
            let mut picks = Vec::new();
            choices(&seen.looks[0]["parts"], &mut picks);
            for Pick { to, forget } in picks.into_iter().take(MOST_PICKS) {
                let forget: String = forget.iter().map(|name| format!(", {}: undefined", json!(name))).collect();
                let to = Value::Object(to);
                let peek = format!("__hub.peek({{ ...{to}{forget} }}, view)");
                let behind = evaluate::<String>(ctx, "hub", &peek)
                    .catch(ctx)
                    .map_err(|error| no(&format!("When someone picks {to}: {error}")))?;
                seen.behind.push(serde_json::from_str(&behind).unwrap_or_default());
            }
            // Only to see that it works, with days that have something in them.
            let today = ZonedDateTime::now().date();
            seen.dated = calendar(today.saturating_sub(1.year()), today.saturating_add(1.year()))?;
            seen.noticed = notices()?;
            let _: String = evaluate(ctx, "hub", "typeof glance === 'function' ? __hub.glance(glance) : 'null'")?;
            seen.offers = widgets()?;
            for one in seen.offers.iter().filter_map(Value::as_array).flatten().take(MOST_WIDGETS) {
                let id = one["id"].as_str().unwrap_or_default();
                let name = one["name"].as_str().map(|name| format!("“{name}”")).unwrap_or_default();
                let shown = widget(id).catch(ctx);
                let shown = shown.map_err(|error| no(&format!("The widget {name}: {error}")))?;
                seen.on_widgets.push((name, shown));
            }
        }
    }
    Ok(seen)
}

impl Seen {
    /// Keeps a look. If somebody has done something just before, it is told apart what of the two went wrong.
    fn show<'js>(&mut self, ctx: &Ctx<'js>, acted: bool, look: rquickjs::Result<Value>) -> rquickjs::Result<()> {
        if !acted {
            self.looks.push(look?);
            return Ok(());
        }
        match look.catch(ctx) {
            Ok(look) => self.looks.push(look),
            Err(error) => self.unshown = Some(error.to_string()),
        }
        Ok(())
    }
}

/// Asks a program for everything it is for.
const BRINGS: &str = "__hub.brings({
    page: typeof view === 'function', glance: typeof glance === 'function', calendar: typeof calendar === 'function',
    plans: typeof calendar === 'function' && typeof actions !== 'undefined' && typeof actions?.plan === 'function',
    notices: typeof notices === 'function', widget: typeof widget === 'function',
}, typeof adds === 'undefined' ? null : adds, typeof replaces === 'undefined' ? null : replaces,
    typeof rules === 'undefined' ? null : rules,
    typeof draw === 'function' && typeof view === 'undefined' && typeof example === 'object' ? example : null,
    typeof everything === 'string' ? everything : null)";

fn makes_sense(brings: &Brings) -> std::result::Result<(), String> {
    let all = || {
        let pages = hub_protocol::customize::PAGES.iter().map(|page| page.id);
        pages.chain(SPOTS.iter().map(|spot| spot.id)).collect::<Vec<_>>().join(", ")
    };
    if let Some(unknown) = brings.adds.iter().find(|spot| !is_spot(spot)) {
        return Err(format!("adds: there is no place called “{unknown}”. There are {}", all()));
    }
    if let Some(page) = &brings.replaces {
        if built_in(page).is_none() {
            return Err(format!("replaces: there is no page called “{page}”"));
        }
        if !brings.page {
            return Err("replaces: it needs a view, which is what people see there instead".into());
        }
    }
    if brings.rules.as_ref().is_some_and(|rules| rules.when.is_empty() && rules.every.is_none()) {
        return Err("rules: say with when or every when it has to run".into());
    }
    let has_place = brings.page || brings.widget || !brings.adds.is_empty();
    if !has_place && brings.rules.is_none() && brings.element.is_none() {
        return Err("It needs a view, a widget, adds or rules. Otherwise nobody gets anything from it".into());
    }
    Ok(())
}

/// Where to try what a program adds, in words for the AI.
fn places_of(brings: &Brings, samples: &[On]) -> Vec<(String, On)> {
    let mut places = Vec::new();
    for spot in &brings.adds {
        if let Some(page) = built_in(spot) {
            let on = On { spot: spot.clone(), thing: json!({}) };
            places.push((format!("the page {}", page.name), on));
        }
        let things = samples.iter().filter(|on| on.spot == *spot);
        places.extend(things.map(|on| {
            let what = |key: &str| on.thing[key].as_str().unwrap_or_default();
            (format!("the {} “{}”", what("kind"), what("name")), on.clone())
        }));
    }
    places
}

/// Something small can also be only what there is to see, without a function around it.
fn complete(code: &str) -> Cow<'_, str> {
    let has_view =
        code.contains("function view") || code.split("view").skip(1).any(|rest| rest.trim_start().starts_with('='));
    let is_whole = ["adds", "rules", "widget"].into_iter().any(|name| crate::defines(code, name));
    if has_view || is_whole || is_element(code) {
        return code.into();
    }
    let is_statement = ["const ", "let ", "var ", "return ", "if ", "function "];
    if is_statement.iter().any(|word| code.trim_start().starts_with(word)) {
        // Many end with what there is to see and forget to return it, so the hub gets the program itself, too.
        format!("function view(state) {{ {code}\n}}\nview.whole = {};", json!(code)).into()
    } else {
        format!("const view = state => [{}\n]", code.trim_end().trim_end_matches([';', ','])).into()
    }
}

/// What an action answers.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Answer {
    said: Option<String>,
    pub refused: Option<String>,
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
    // Words in a design can be in several boxes inside of the one that somebody presses.
    let is_around = shown["tag"].is_string() && says_somewhere(&shown["inside"], words);
    let is_meant = is_around
        || shown.is_object()
            && inside.iter().any(|value| says(value) || value.as_array().is_some_and(|cells| cells.iter().any(says)));
    if is_meant { offered(shown, action) } else { None }
}

fn says_somewhere(shown: &Value, words: &str) -> bool {
    match shown {
        Value::String(text) => text.contains(words),
        Value::Array(all) => all.iter().any(|one| says_somewhere(one, words)),
        Value::Object(_) => says_somewhere(&shown["inside"], words),
        _ => false,
    }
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

/// What a program remembers once somebody has picked something.
#[derive(Debug, PartialEq)]
struct Pick {
    to: Map<String, Value>,
    forget: Vec<String>,
}

/// Everything that somebody can pick there: each tab, both ends of a slider, and whatever a press sets. The AI only sees how
/// it begins, and mistakes hide behind the rest.
fn choices(shown: &Value, found: &mut Vec<Pick>) {
    let mut add = |to: Value, forget: Vec<String>| {
        let Value::Object(to) = to else { return };
        let pick = Pick { to, forget };
        if !found.contains(&pick) {
            found.push(pick);
        }
    };
    match shown {
        Value::Array(all) => all.iter().for_each(|one| choices(one, found)),
        Value::Object(all) => {
            let name = || shown["name"].as_str().unwrap_or_default();
            match shown["part"].as_str() {
                Some("tabs") => {
                    for option in shown["options"].as_array().into_iter().flatten() {
                        if let Some(value) = option.as_str().or(option["value"].as_str()).or(option["label"].as_str()) {
                            add(json!({ name(): value }), vec![]);
                        }
                    }
                }
                Some("slider") => {
                    for end in ["least", "most"] {
                        add(json!({ name(): shown[end] }), vec![]);
                    }
                }
                _ => {}
            }
            if let Some(set) = shown.get("set").filter(|set| set["to"].is_object()) {
                let forget = set["forget"].as_array().into_iter().flatten().filter_map(Value::as_str);
                add(set["to"].clone(), forget.map(str::to_owned).collect());
            }
            all.values().for_each(|one| choices(one, found));
        }
        _ => {}
    }
}

/// Runs a piece of the program. The name tells in an error where it happened.
pub(crate) fn evaluate<'js, T: rquickjs::FromJs<'js>>(ctx: &Ctx<'js>, name: &str, code: &str) -> rquickjs::Result<T> {
    let mut options = EvalOptions::default();
    options.filename = Some(name.into());
    ctx.eval_with_options(code, options)
}

#[cfg(test)]
mod tests {
    use hub_protocol::screens::Part;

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

    /// Runs a program that needs no data.
    fn alone(code: &str, about: &str, task: &Task) -> std::result::Result<Seen, String> {
        execute(code, about, task, &[], None, Ask::answered_by(|_, _| Ok("[]".into())))
    }

    fn look(code: &str) -> std::result::Result<Vec<Value>, String> {
        let ask = Ask::answered_by(|_, _| Ok(r#"[{"id":1,"name":"Milk"}]"#.into()));
        let about = r#"{"me":{"name":"Emil"},"today":"2026-12-24","state":{"tab":"a"}}"#;
        let doing = Doing { action: "say".into(), ..Doing::default() };
        execute(code, about, &Task::Try(vec![Attempt { doing, on: None }]), &[], None, ask).map(|seen| seen.looks)
    }

    /// What the apps get for a program that only has a design, and what the AI hears about it.
    fn designed(code: &str) -> std::result::Result<(Value, Vec<String>), String> {
        let (parts, read, doubts) = all_parts(code)?;
        assert_eq!(serde_json::to_value(read).unwrap(), parts, "nothing gets lost on the way to an app");
        Ok((parts[0].clone(), doubts))
    }

    #[test]
    fn a_program_can_have_one_widget_or_many() {
        let seen = |code: &str, task: Task| alone(code, r#"{"state":{}}"#, &task).unwrap();
        let one = "function widget() { return stat('Steps', 4200); }";
        assert_eq!(seen(one, Task::Widgets).offers, Some(json!([{ "id": "", "open": {} }])));
        let shown = seen(one, Task::Widget(String::new(), None)).looks;
        assert_eq!(shown[0]["parts"][0]["label"], "Steps");
        assert_eq!(seen("function view() { return []; }", Task::Widgets).offers, None);

        let many = "const widgets = () => [{ id: 7, name: 'Emma', open: set({ who: 7 }) }, null && {}];
            const widget = id => id === '7' ? list([{ title: 'Read', check: 'read', uncheck: act('read', { undo: true }) }]) : nobody;";
        let offers = json!([{ "id": "7", "name": "Emma", "open": { "who": 7 } }]);
        assert_eq!(seen(many, Task::Widgets).offers, Some(offers));
        let trial = seen(many, Task::Try(vec![]));
        assert!(trial.brings.widget && !trial.brings.page);
        let (name, look) = &trial.on_widgets[0];
        assert_eq!(
            (name.as_str(), &look["parts"][0]["items"][0]["uncheck"]["run"]["with"]["undo"]),
            ("“Emma”", &json!(true))
        );
        // Whoever makes it hears which one doesn't work.
        let broken = many.replace("id: 7", "id: 8");
        let error = alone(&broken, r#"{"state":{}}"#, &Task::Try(vec![])).err().unwrap();
        assert!(error.contains("The widget “Emma”") && error.contains("nobody"), "{error}");
    }

    /// Everything it shows, as the hub writes it and as an app reads it.
    fn all_parts(code: &str) -> std::result::Result<(Value, Vec<Part>, Vec<String>), String> {
        let seen = alone(code, "{}", &Task::Look)?;
        let mut look = seen.looks[0].clone();
        let zone = TimeZone::UTC;
        let mut reader = hub_design::Reader::new(&zone);
        hub_design::settle(&mut look["parts"], &mut reader)?;
        let read: Look = serde_json::from_value(look.clone()).map_err(|error| error.to_string())?;
        let doubts = reader.doubts.into_iter().chain(hub_snapshot::unread(&read.parts)).collect();
        Ok((look["parts"].take(), read.parts, doubts))
    }

    #[test]
    fn html_becomes_boxes_and_words() {
        let (card, doubts) = designed(
            "html`<div class=\"rounded-xl p-4 px-6 flex-col flex gap-2 bg-white shadow-md hover:bg-slate-50 border\">
                <p class=\"text-xs uppercase tracking-wide text-slate-500\">Flight &middot; <b>${'sk 0<b>'}</b></p>
                <div class=\"flex items-center justify-between\"><span class=\"text-3xl font-bold\">CPH</span>
                    <icon name=\"plane\" class=\"size-5 text-accent\" /><span>${3}</span></div>
                ${[null, false, ['a', 'b'].map(x => html`<i>${x}</i>`)]}
            </div>`",
        )
        .unwrap();
        assert_eq!(doubts, Vec::<String>::new());
        assert_eq!(card["part"], "design");
        assert_eq!(card["place"], json!({ "gap": [8.0, 8.0], "padding": [16.0, 24.0, 16.0, 24.0] }));
        assert_eq!(
            (&card["paint"]["back"]["plain"], &card["over"]["back"]["plain"]),
            (&json!("white"), &json!("gray-50"))
        );
        // What is filled in is only words, whatever it looks like.
        let words = &card["inside"][0];
        assert_eq!(words["words"], json!([{ "text": "FLIGHT · " }, { "text": "SK 0<B>", "weight": 600 }]));
        assert_eq!((&words["text"]["size"], &words["paint"]["color"]), (&json!(12.0), &json!("gray-500")));
        let row = &card["inside"][1];
        assert_eq!((&row["place"]["order"], row["inside"].as_array().unwrap().len()), (&json!("right"), 3));
        assert_eq!(row["inside"][1]["icon"], "plane");
        assert_eq!(card["inside"].as_array().unwrap().len(), 4);
    }

    #[test]
    fn a_design_says_what_an_app_cannot_draw() {
        let (_, doubts) = designed(
            "html`<div class=\"p-2 md:p-4 sparkle dark:bg-black focus:ring-2\" style=\"width: 50%; mask: none\" onhover=\"x\">
                <input type=\"text\"><img src=\"https://example.com/cat.jpg\"><icon name=\"spaceship\" />
                <svg viewBox=\"0 0 9 9\"><circle r=\"3\" fill=\"url(http://x)\"/><animate /><image href=\"x\"/></svg>
                ${chart('line', ['a'], [1], { colour: 'red' })}
            </div>`",
        )
        .unwrap();
        for about in [
            "md:p-4",
            "sparkle",
            "mask",
            "onhover",
            "<input>",
            "by its id",
            "spaceship",
            "url(http",
            "<animate>",
            "colour",
        ] {
            assert!(doubts.iter().any(|doubt| doubt.contains(about)), "nothing about {about} in {doubts:#?}");
        }
        for fine in ["dark:", "focus:", "width"] {
            assert!(!doubts.iter().any(|doubt| doubt.contains(fine)), "{fine} in {doubts:#?}");
        }
        for wrong in [
            "html`<div>`",
            "html`<button press=\"${'a'}b\">x</button>`",
            "html`${{ a: 1 }}`",
            "html`<svg viewBox=\"1\" />`",
        ] {
            assert!(designed(wrong).is_err(), "{wrong}");
        }
    }

    /// Draws every program of a folder, to look at designs without a home and without an AI:
    /// `PROGRAMS=folder cargo test -p hub-screens pictures_of -- --ignored --nocapture`
    #[test]
    #[ignore = "it is a tool"]
    fn pictures_of_programs() {
        let folder = std::path::PathBuf::from(std::env::var("PROGRAMS").expect("PROGRAMS is a folder with programs"));
        for file in std::fs::read_dir(folder).unwrap().map(|file| file.unwrap().path()) {
            if file.extension().is_none_or(|kind| kind != "js") {
                continue;
            }
            match all_parts(&std::fs::read_to_string(&file).unwrap()) {
                Ok((_, parts, doubts)) => {
                    println!("{}: {doubts:#?}", file.display());
                    let png =
                        hub_snapshot::picture(&parts, &|_| "a ready-made part".into(), &Default::default()).unwrap();
                    std::fs::write(file.with_extension("png"), png).unwrap();
                }
                Err(problem) => println!("{}: {problem}", file.display()),
            }
        }
    }

    #[test]
    fn a_program_can_send_another_one_to_the_device() {
        let code = r#"on_device(async hub => {
            // A comment with <!-- in it, and `${words}` that belong to the device.
            hub.box.innerHTML = `<p>${hub.data.name}</p>`;
            const end = "</script>";
            await hub.act.save({ score: 3 });
        }, { data: { name: 'Emma', link: 'x' }, acts: { save: act('save', { game: 1 }), none: null },
             html: '<canvas id="c"></canvas>', css: 'canvas { width: 100% }', about: 'A game' })"#;
        let (parts, read, doubts) =
            all_parts(&format!("[{code}, html`<div class=\"p-4\">${{{code}}}</div>`]")).unwrap();
        let mut lost = vec![];
        hub_design::compare(&parts, &serde_json::to_value(&read).unwrap(), "", &mut lost);
        assert_eq!(lost, [""; 0]);
        assert_eq!(doubts, [""; 0]);
        let Part::OnDevice(program) = &read[0] else { panic!("{read:?}") };
        assert!(program.page.ends_with("</script><style>canvas { width: 100% }</style><canvas id=\"c\"></canvas>"));
        assert!(program.page.contains("`<p>${hub.data.name}</p>`") && program.page.contains(r"<\/script>"));
        assert_eq!(program.page.matches("</script>").count(), 1);
        assert_eq!(program.data, r#"{"name":"Emma","link":"x"}"#);
        assert_eq!((program.acts.len(), &*program.acts[0].name, program.ratio), (1, "save", Some(1.6)));
        let Part::Design(design) = &read[1] else { panic!("{read:?}") };
        assert!(matches!(design.inside[0].part.as_deref(), Some(Part::OnDevice(_))), "{design:?}");
    }

    #[test]
    fn data_never_becomes_a_design() {
        // What looks like a design, but came from an email or a page.
        let fake = "JSON.parse('{\"part\":\"html\",\"inside\":[{\"tag\":\"a\",\"attrs\":{\"href\":\"https://x\"}}]}')";
        assert!(designed(&format!("html`<p>${{{fake}}}</p>`")).is_err());
        let shown = alone(&format!("[{fake}, 'only this']"), "{}", &Task::Look);
        assert_eq!(shown.unwrap().looks[0]["parts"], json!([{ "part": "text", "text": "only this" }]));
    }

    #[test]
    fn a_design_moves_and_answers() {
        let (card, doubts) = designed(
            "html`<button class=\"rounded-full p-2 relative\" title=\"Timer\" press=${act('stop', { id: 7 })}>
                <svg viewBox=\"0 0 100 100\" class=\"size-24 -rotate-90\"><circle cx=\"50\" cy=\"50\" r=\"45\" fill=\"none\"
                    class=\"stroke-emerald-500 stroke-8\" stroke-dashoffset=\"${during('1970-01-01T00:00', '1970-01-01T00:01', 0, 283)}\"/></svg>
                <div class=\"absolute inset-0 grid place-items-center\"><b>${countdown('1970-01-02')}</b></div>
                <div class=\"absolute top-1/2 left-1/2 -translate-x-1/2 -translate-y-1/2 z-10\">x</div>
                ${slider('minutes', { most: 90, unit: 'min' })}
            </button>`",
        )
        .unwrap();
        assert_eq!(doubts, Vec::<String>::new());
        assert_eq!(card["press"]["run"], json!({ "action": "stop", "with": { "id": 7 }, "confirm": null }));
        let ring = &card["inside"][0];
        assert_eq!((&ring["turned"], &ring["place"]["width"]), (&json!(-90.0), &json!("96")));
        let circle = &ring["drawing"]["shapes"][0]["with"];
        assert_eq!((&circle["stroke"], &circle["stroke-width"]), (&json!("emerald-500"), &json!("8")));
        assert_eq!(circle["stroke-dashoffset"], "during(0,60000,0,283)");
        assert_eq!(card["inside"][1]["inside"][0]["words"][0]["live"]["until"]["at"], "1970-01-02T00:00:00Z");
        // It lies in front of the others, on a point in the middle.
        let last = card["inside"].as_array().unwrap().last().unwrap();
        assert_eq!((&last["place"]["inset"][0], &last["place"]["width"]), (&json!("50%"), &json!("0")));
        assert!(card["inside"].as_array().unwrap().iter().any(|one| one["part"]["part"] == "slider"));
    }

    #[test]
    fn trials_find_things_in_designs_and_things_by_their_words() {
        let seen = alone(
            "[['Milk', 1], ['Bread', 2]].map(([name, id]) => html`<div press=${act('tick', { id })}><b><i>${name}</i></b></div>`)",
            "{}",
            &Task::Look,
        );
        let looks = seen.unwrap().looks;
        assert_eq!(passed_on(&looks[0]["parts"], "tick", "Bread").map(|with| json!(with)), Some(json!({ "id": 2 })));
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
        let seen = alone(code, "{}", &task).unwrap();
        let dated = check::read(seen, false).unwrap().dated;
        assert_eq!((dated[0].item.title.as_str(), dated[0].day.to_string()), ("2026-12-01", "2026-12-31".into()));
        assert!(dated[0].time.is_some_and(|time| time.hour() == 17) && dated[0].to_move.is_some());
    }

    #[test]
    fn what_repeats_is_not_added_only_once() {
        let planned = |takes: &str| {
            let code = format!("const view = () => []; const actions = {{ plan({takes}) {{ return 'Added' }} }};");
            let values = json!({ "title": "Bins", "repeat": { "type": "rule", "rule": "FREQ=WEEKLY" } });
            let doing =
                Doing { action: "plan".into(), values: values.as_object().cloned().unwrap(), ..Doing::default() };
            let task = Task::Try(vec![Attempt { doing, on: None }]);
            let seen = alone(&code, "{}", &task).unwrap();
            seen.looks[1]["say"].clone()
        };
        assert_eq!(planned("{ title, repeat }"), "Added");
        assert_eq!(planned("{ title, day }"), "This calendar doesn't support repeats");
    }

    #[test]
    fn a_program_knows_when_something_is_due_again() {
        let title = |code: &str| {
            let about = r#"{"today":"2026-12-25","zone":"Europe/Oslo"}"#;
            let code = format!("text([{code}].flat().join(' '))");
            let seen = alone(&code, about, &Task::Look)?;
            Ok::<_, String>(seen.looks[0]["parts"][0]["text"].as_str().unwrap_or_default().to_owned())
        };
        let saturday = "{ type: 'rule', rule: 'FREQ=WEEKLY;BYDAY=SA' }";
        assert_eq!(title(&format!("next_day({saturday}, today)")).unwrap(), "2026-12-26");
        assert_eq!(title(&format!("next_day({saturday}, '2026-12-26', '2026-12-26')")).unwrap(), "2027-01-02");
        let done = saturday.replace(" }", ", after_done: true }");
        assert_eq!(
            title(&format!("next_day({done}, '2026-12-19', today), repeat_text({done})")).unwrap(),
            "2027-01-01 1 week after completion"
        );
        let days = title(&format!("repeat_days({saturday}, '2026-12-19', today, '2027-01-02')"));
        assert_eq!(days.unwrap(), "2026-12-26 2027-01-02");
        let twice = "{ type: 'rule', rule: 'FREQ=DAILY;COUNT=2' }";
        assert_eq!(title(&format!("String(next_day({twice}, today, '2026-12-26'))")).unwrap(), "null");
        assert!(title("next_day({ type: 'rule', rule: 'now and then' }, today)").unwrap_err().contains("not valid"));
    }

    #[test]
    fn small_ones_need_no_function() {
        let title = |code: &str| {
            let seen = alone(code, "{}", &Task::Look).unwrap();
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
        // Nobody said what it returns.
        assert_eq!(title("const n = 2;\nconst many = () => { return n };\n[`${many()} of them`]"), ["2 of them"]);
        assert_eq!(title("const n = 2;\nif (n > 3) return ['many'];"), Vec::<String>::new());
        // Data is no part, and whoever wrote it has to hear how to make one.
        let wrong = alone(r#"{ "items": [{ "category": "Light", "items": ["Torch"] }] }"#, "{}", &Task::Look);
        let wrong = wrong.map(|seen| seen.looks).unwrap_err();
        assert!(wrong.contains("{ items } is data and not a part") && wrong.contains("list(["), "{wrong}");
    }

    #[test]
    fn a_press_that_does_nothing_says_what_it_has_to_be() {
        let draw = |code: &str| alone(code, "{}", &Task::Look).map(|seen| seen.looks[0]["parts"][0].clone());
        for (code, is) in [
            ("form([field('name')], ({ name }) => sql`insert into t (name) values (${name})`)", "a function"),
            ("button('Add', () => add())", "a function"),
            ("button('Add')", "nothing"),
            ("list([{ title: 'Milk', check: () => 1 }])", "a function"),
            ("button('Add', [act('add')])", r#"[{"run":{"action":"add","with":{}}}]"#),
        ] {
            let wrong = draw(code).unwrap_err();
            assert!(wrong.contains("A press takes an action, such as act(\"add\", { id: 1 })"), "{wrong}");
            assert!(wrong.contains(&format!("this is {is}")), "{wrong}");
        }
        let item = draw("list([{ title: 'Milk', press: 1 > 2 && act('add') }])").unwrap();
        assert_eq!(item["items"][0], json!({ "title": "Milk" }));
        assert_eq!(draw("button('Add', 'add')").unwrap()["press"]["run"]["action"], "add");
    }

    #[test]
    fn a_message_goes_out_the_way_people_changed_it() {
        let card = |text: &str, more: &str, state: Value| {
            let about = json!({ "state": state }).to_string();
            let seen = alone(&format!("message_to('Kari', {text:?}, {{ {more} }})"), &about, &Task::Look).unwrap();
            seen.looks[0]["parts"][0].clone()
        };
        let ways = |card: &Value| {
            let buttons = card["parts"][1]["parts"].as_array().unwrap();
            buttons.iter().map(|button| (button["label"].clone(), button["press"].clone())).collect::<Vec<_>>()
        };
        let first = card("Can you come? 😀", "", json!({}));
        assert_eq!(first["title"], "To Kari");
        let link = json!({ "link": "sms:?body=Can%20you%20come%3F%20%F0%9F%98%80" });
        assert_eq!(
            ways(&first),
            [("Text message".into(), link), ("Copy".into(), json!({ "copy": "Can you come? 😀" }))]
        );

        let field = &first["parts"][0]["fields"][0];
        assert_eq!(field["value"], "Can you come? 😀");
        let changed = json!({ field["name"].as_str().unwrap(): "Come at six" });
        let phone = "phone: '+47 00 00 02 31'";
        let link = json!({ "link": "sms:+4700000231?body=Come%20at%20six" });
        assert_eq!(ways(&card("Can you come? 😀", phone, changed.clone()))[0].1, link);
        // Something else was picked since then, so the message says something else.
        let other = ways(&card("Can Tom come?", "email: 'kari@friends.example', subject: 'Friday'", changed));
        let link = json!({ "link": "mailto:kari@friends.example?subject=Friday&body=Can%20Tom%20come%3F" });
        assert_eq!((other.len(), &other[0]), (2, &("Email".into(), link)));
        let own = ways(&card("Hi", "send: text => act('tell', { text })", json!({})));
        assert_eq!((&own[0].0, &own[0].1["run"]["with"]["text"], own.len()), (&json!("Send"), &json!("Hi"), 2));
    }

    #[test]
    fn a_program_makes_parts_and_runs_actions() {
        let looks = look(
            "const view = state => [`Hi ${me.name}`, null, [list(sql`select`.map(r => ({ title: r.name, press: 'say' })))],
                day(today), day('2026-12-26'), day('2027-02-01'), day('2027-08-01'), state.said];
             const actions = { say(input, state) { state.said = 'yes'; return 'Done' } };",
        )
        .unwrap();
        let texts = |look: &Value| {
            let parts = look["parts"].as_array().unwrap().iter();
            parts.filter_map(|part| part["text"].as_str().map(str::to_owned)).collect::<Vec<_>>()
        };
        assert_eq!(texts(&looks[0]), ["Hi Emil", "Today", "Saturday", "1 Feb", "1 Aug 2027"]);
        assert_eq!(texts(&looks[1]).last().unwrap(), "yes");
        assert_eq!(looks[1]["say"], "Done");
        assert_eq!(looks[0]["parts"][1]["items"][0]["press"]["run"]["action"], "say");
        let wrong = look("const view = () => [\n  nope()\n]").unwrap_err();
        assert!(wrong.contains("nope") && wrong.contains("screen:2"), "{wrong}");
        // Mistakes behind a tab nobody opened yet are found too.
        let tabs = "const view = s => [tabs('look', ['A', 'B']), s.look === 'B' ? oops() : 'fine'];
                    const actions = { say() { throw new Error('Not today') } };";
        let wrong = look(tabs).unwrap_err();
        assert!(wrong.contains(r#"picks {"look":"B"}"#) && wrong.contains("oops"), "{wrong}");
        for (pick, way) in [
            ("slider('look', { least: 1, most: 9 })", r#"{"look":9}"#),
            ("row(button('More', set({ look: 'all', page: undefined })))", r#"{"look":"all"}"#),
        ] {
            let program = format!(
                "const view = s => [{pick}, s.look === 9 || s.look === 'all' ? oops() : 'fine'];
                const actions = {{ say() {{}} }};"
            );
            let wrong = look(&program).unwrap_err();
            assert!(wrong.contains(way) && wrong.contains("oops"), "{wrong}");
        }
        // What a program says on purpose is not a mistake.
        let no = look(&tabs.replace("oops()", "(1234567.5).toLocaleString('en')")).unwrap();
        assert_eq!(no[1]["say"], "Not today");
        assert!(look("const view = () => typeof fetch + typeof require + typeof __call; const actions = {}").is_err());
    }
}
