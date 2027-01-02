//! Every version of every program, in the database it is about. The newest row of a program counts, and nothing is ever
//! written over, so each change can be undone.

use std::{
    collections::{HashMap, hash_map::Entry},
    sync::Arc,
};

use hub_home::{ForPeople, Home, HomeError, Reading, Steps, Tables};
use hub_protocol::{
    Audience,
    customize::{Customization, CustomizationState},
    screens::{Addition, Everything, Screen},
};
use sqlx::{Connection, PgConnection, types::Json};
use uuid::Uuid;

use crate::{Brings, ScreenError};

/// Why there is a version that the hub went back to.
pub(crate) const RESTORED: &str = "Restored automatically because the newer version had an error";

/// The newest version of a screen.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Row {
    /// Of this version.
    pub id: Uuid,
    pub screen: Uuid,
    pub name: String,
    pub icon: String,
    pub about: String,
    pub code: String,
    /// What is wrong with it, if it turned out not to work and there was nothing to go back to.
    pub broken: Option<String>,
    #[sqlx(json(nullable))]
    brings: Option<Brings>,
}

impl Row {
    #[cfg(test)]
    pub(crate) fn new(screen: Uuid, name: &str, code: &str) -> Self {
        let (name, code) = (name.to_owned(), code.to_owned());
        let (icon, about) = Default::default();
        Self { id: Uuid::nil(), screen, name, icon, about, code, broken: None, brings: None }
    }

    pub fn brings(&self) -> Brings {
        self.brings.clone().unwrap_or_else(|| Brings::guess(&self.code)).known()
    }

    pub(crate) fn shown(self, audience: Audience) -> Screen {
        let mut brings = self.brings();
        // The page of the apps works without it, so that one is back until this is repaired.
        if self.broken.is_some() {
            brings.replaces = None;
        }
        // What everyone sees cannot show what somebody keeps to themselves.
        let everything = brings.everything.filter(|_| audience == Audience::Private);
        let adds = brings.adds.into_iter().map(|spot| Addition { spot, from: self.screen });
        Screen {
            id: self.screen,
            name: self.name,
            icon: self.icon,
            about: self.about,
            audience,
            others: vec![],
            everything: everything.map(|name| Everything { id: self.screen, name }),
            page: brings.page,
            element: brings.element.map(|element| element.tag),
            adds: adds.collect(),
            replaces: brings.replaces,
            home: None,
        }
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Version {
    pub id: Uuid,
    pub why: String,
    pub created_at: jiff_sqlx::Timestamp,
    pub broken: Option<String>,
}

/// What a screen becomes.
#[derive(Debug, Clone, Default)]
pub struct Change<'a> {
    pub screen: Uuid,
    pub name: &'a str,
    pub icon: &'a str,
    pub about: &'a str,
    pub code: &'a str,
    /// What is new, in one sentence.
    pub why: &'a str,
    /// What the program is for, if it was tried out.
    pub brings: Option<&'a Brings>,
    /// Whether it came with the hub, and gets better with its updates.
    pub from_hub: bool,
    pub by: Maker,
}

/// Who changes something. Nobody means that the hub does it automatically.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Maker {
    pub person: Option<Uuid>,
    /// Whether the AI does it for them.
    pub assistant: bool,
}

pub static TABLES: Tables = Tables::new(
    || sqlx::migrate!(),
    "_screen_migrations",
    &[("screens", "brings", "jsonb"), ("customizations", "changes", "jsonb"), ("to_dos", "list", "uuid")],
)
.for_people(&[
    ForPeople { table: "to_dos", title: "Tasks", about: "The tasks on your lists", kind: "task" },
    ForPeople { table: "to_do_lists", title: "Lists", about: "Your to-do lists and shopping lists", kind: "to_dos" },
]);

/// Puts the tables for pages, and what is shown on the page To-do, into the hub's database.
pub async fn furnish(home: &Home) -> Result<(), HomeError> {
    TABLES.furnish(home).await?;
    home.leave_out_of_changes(&["judgments"]).await?;
    // The apps list all pages, and what is shown on them has tables of its own.
    home.leave_out_of_search(&[("screens", &["*"]), ("customizations", &["*"]), ("judgments", &["*"])]).await?;
    // Only the page To-do can read these.
    const NOTED_BY_THE_PAGE: [&str; 8] =
        ["away", "by_hand", "first_due", "moved_from", "repeat_of", "turn_of", "turns", "when_away"];
    home.leave_out_of_search(&[("to_dos", &NOTED_BY_THE_PAGE)]).await
}

/// The newest version of each, the ones that were there first in front, so that they keep their places.
const NEWEST: &str = "select id, screen, name, icon, about, code, broken, brings from (
        select distinct on (screen) *, min(created_at) over (partition by screen) as first from screens
        order by screen, id desc
    ) newest where not removed order by first, screen";

/// The screens in one database.
pub async fn list(home: &Home) -> Result<Vec<Row>, ScreenError> {
    let read = async { list_in(&mut *home.connection().await?).await };
    home.once("screens", read).await.map(Arc::unwrap_or_clone)
}

pub(crate) async fn list_in(connection: &mut PgConnection) -> Result<Vec<Row>, ScreenError> {
    Ok(sqlx::query_as(NEWEST).fetch_all(connection).await?)
}

/// Returns the id of the new version.
pub async fn save(home: &Home, change: &Change<'_>) -> Result<Uuid, ScreenError> {
    let insert = "insert into screens (screen, name, icon, about, code, why, brings, made_by, by_assistant, from_hub)
        values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) returning id";
    let query = sqlx::query_scalar(insert).bind(change.screen).bind(change.name).bind(change.icon);
    let query = query.bind(change.about).bind(change.code).bind(change.why).bind(change.brings.map(Json));
    let query = query.bind(change.by.person).bind(change.by.assistant).bind(change.from_hub);
    Ok(query.fetch_one(&mut *home.connection().await?).await?)
}

/// Returns the id of the version that says so, which can be undone like any other.
pub async fn remove(home: &Home, screen: Uuid, why: &str, by: Maker) -> Result<Uuid, ScreenError> {
    let query = "insert into screens (screen, name, icon, about, code, why, brings, made_by, by_assistant, removed)
        select screen, name, icon, about, code, $2, brings, $3, $4, true from screens
        where screen = $1 order by id desc limit 1 returning id";
    let query = sqlx::query_scalar(query).bind(screen).bind(why).bind(by.person).bind(by.assistant);
    query.fetch_optional(&mut *home.connection().await?).await?.ok_or(ScreenError::NotFound)
}

/// The newest versions of a screen, the newest first.
pub async fn history(home: &Home, screen: Uuid) -> Result<Vec<Version>, ScreenError> {
    let query = "select id, why, created_at, broken from screens where screen = $1 order by id desc limit 20";
    Ok(sqlx::query_as(query).bind(screen).fetch_all(&mut *home.connection().await?).await?)
}

/// The program of an earlier version.
pub async fn code_of(home: &Home, screen: Uuid, version: Uuid) -> Result<Option<String>, ScreenError> {
    let query = sqlx::query_scalar("select code from screens where screen = $1 and id = $2");
    Ok(query.bind(screen).bind(version).fetch_optional(&mut *home.connection().await?).await?)
}

/// Versions from before this one that could take its place, the newest first. Not those that somebody has undone, or that
/// turned out to be broken.
pub(crate) async fn before(home: &Home, row: &Row) -> Result<Vec<Row>, ScreenError> {
    let mut connection = home.connection().await?;
    let steps = steps(&mut connection, row.screen).await?;
    let earlier = std::iter::successors(steps.counts(), |version| steps.before(*version)).skip(1);
    let earlier: Vec<Uuid> = earlier.collect();
    let query = "select id, screen, name, icon, about, code, broken, brings from screens
        where id = any($1) and not removed and broken is null and code <> $2 order by id desc limit 5";
    Ok(sqlx::query_as(query).bind(earlier).bind(&row.code).fetch_all(&mut *connection).await?)
}

async fn steps(connection: &mut PgConnection, screen: Uuid) -> Result<Steps, sqlx::Error> {
    let query = "select id, copy_of, removed from screens where screen = $1 order by id desc";
    Ok(Steps(sqlx::query_as(query).bind(screen).fetch_all(connection).await?))
}

/// Writes down what is wrong with a version. It stays that way, because what works for one person may fail for another,
/// and every change of this tells all apps to look again.
pub(crate) async fn mark(home: &Home, version: Uuid, problem: &str) -> Result<(), ScreenError> {
    let query = "update screens set broken = $2
        where broken is null and id in ($1, (select copy_of from screens where id = $1))";
    sqlx::query(query).bind(version).bind(problem).execute(&mut *home.connection().await?).await?;
    // Somebody may have been looking at it.
    Reading::forget();
    Ok(())
}

/// Puts an earlier program in the place of one that does not work. False if somebody has changed it in the meantime.
pub(crate) async fn go_back(home: &Home, broken: &Row, problem: &str, to: &Row) -> Result<bool, ScreenError> {
    let mut connection = home.connection().await?;
    let mut tx = connection.begin().await?;
    // Several people may look at it at the same time.
    let newest = "select id from screens where screen = $1 order by id desc limit 1 for update";
    let newest: Option<Uuid> = sqlx::query_scalar(newest).bind(broken.screen).fetch_optional(&mut *tx).await?;
    if newest != Some(broken.id) {
        return Ok(false);
    }
    let mark = "update screens set broken = $2 where id in ($1, (select copy_of from screens where id = $1))";
    sqlx::query(mark).bind(broken.id).bind(problem).execute(&mut *tx).await?;
    let restore = "insert into screens (screen, name, icon, about, code, why, brings, copy_of)
        select $2, $3, $4, about, code, $5, brings, id from screens where id = $1";
    let restore = sqlx::query(restore).bind(to.id).bind(broken.screen).bind(&broken.name).bind(&broken.icon);
    let restore = restore.bind(RESTORED);
    restore.execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(true)
}

#[derive(sqlx::FromRow)]
struct Made {
    id: Uuid,
    screen: Uuid,
    name: String,
    why: String,
    made_by: Option<Uuid>,
    by_assistant: bool,
    created_at: jiff_sqlx::Timestamp,
    broken: bool,
}

/// What was changed about the screens in this database lately, the newest first. Going back to a version is not a change
/// of its own, it shows in the state of the others.
pub(crate) async fn changes(home: &Home, whose: Audience) -> Result<Vec<Customization>, ScreenError> {
    let query = "select id, screen, name, why, made_by, by_assistant, created_at, broken is not null as broken
        from screens where copy_of is null and not from_hub order by id desc limit 100";
    let mut connection = home.connection().await?;
    let made: Vec<Made> = sqlx::query_as(query).fetch_all(&mut *connection).await?;
    let mut counting: HashMap<Uuid, Option<Uuid>> = HashMap::new();
    for made in &made {
        if let Entry::Vacant(place) = counting.entry(made.screen) {
            place.insert(steps(&mut connection, made.screen).await?.counts());
        }
    }
    let told = made.into_iter().map(|made| Customization {
        state: match counting[&made.screen] {
            Some(counts) if counts == made.id => CustomizationState::Active,
            Some(counts) if counts > made.id => CustomizationState::Replaced,
            _ => CustomizationState::Undone,
        },
        id: made.id,
        screen: Some(made.screen),
        title: made.name,
        why: made.why,
        audience: whose,
        by: made.made_by,
        by_assistant: made.by_assistant,
        at: made.created_at.to_jiff(),
        broken: made.broken,
    });
    Ok(told.collect())
}

/// Undoes the change that counts now: the version before is back, or the screen is gone if there was none. False if this
/// database has no such change, and refused if something newer has taken its place.
pub async fn undo(home: &Home, version: Uuid, by: Maker, is_free: bool) -> Result<bool, ScreenError> {
    let mut connection = home.connection().await?;
    let mut tx = connection.begin().await?;
    let Some(Found { screen, name }) = found(&mut tx, version).await? else { return Ok(false) };
    let steps = steps(&mut tx, screen).await?;
    if steps.counts() != Some(version) {
        return Err(ScreenError::Refused(format!(
            "“{name}” has been changed since then. Undo the newer change first."
        )));
    }
    let before = steps.before(version);
    copy(&mut tx, before.unwrap_or(version), "Undid the last change", by, before.is_none(), is_free).await?;
    tx.commit().await?;
    Ok(true)
}

/// Makes an earlier version the newest one again.
pub(crate) async fn restore(home: &Home, version: Uuid, by: Maker, is_free: bool) -> Result<bool, ScreenError> {
    let mut connection = home.connection().await?;
    let mut tx = connection.begin().await?;
    if found(&mut tx, version).await?.is_none() {
        return Ok(false);
    }
    copy(&mut tx, version, "Restored an earlier version", by, false, is_free).await?;
    tx.commit().await?;
    Ok(true)
}

#[derive(sqlx::FromRow)]
struct Found {
    screen: Uuid,
    name: String,
}

/// Nobody else can go back to it, or to what was before it, until the end of the transaction.
async fn found(connection: &mut PgConnection, version: Uuid) -> Result<Option<Found>, ScreenError> {
    let query = "select screen, name from screens where id = $1 and screen is not null for update";
    match sqlx::query_as(query).bind(version).fetch_optional(connection).await {
        Err(sqlx::Error::Database(error)) if error.code().as_deref() == Some("42P01") => Ok(None),
        other => Ok(other?),
    }
}

/// Goes back to a version, or removes the program if `is_gone`. `is_free` says whether this person may replace a page of
/// the apps here.
async fn copy(
    connection: &mut PgConnection,
    from: Uuid,
    why: &str,
    by: Maker,
    is_gone: bool,
    is_free: bool,
) -> Result<(), ScreenError> {
    let query = "select not removed and brings->>'replaces' is not null from screens where id = $1";
    let replaces: Option<bool> = sqlx::query_scalar(query).bind(from).fetch_one(&mut *connection).await?;
    if replaces == Some(true) && !is_gone && !is_free {
        return Err(ScreenError::Forbidden(ONLY_ADMINISTRATORS_REPLACE.into()));
    }
    let query = "insert into screens
            (screen, name, icon, about, code, why, brings, broken, made_by, by_assistant, removed, copy_of)
        select screen, name, icon, about, code, $2, brings, broken, $3, $4, removed or $5, coalesce(copy_of, id)
        from screens where id = $1";
    let query = sqlx::query(query).bind(from).bind(why).bind(by.person).bind(by.assistant).bind(is_gone);
    query.execute(connection).await?;
    Ok(())
}

/// The page of the apps that somebody wants to replace for everyone is one that the others count on.
pub const ONLY_ADMINISTRATORS_REPLACE: &str =
    "Only administrators can replace a page for everyone at home. You can replace it for yourself.";
