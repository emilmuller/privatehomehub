//! Every version of every automation, in the database of those who see it. The newest row counts, and nothing is ever
//! written over, so each change can be undone.

use hub_home::{Home, HomeError, Steps, Tables};
use sqlx::{Connection, PgConnection};
use uuid::Uuid;

use crate::{Maker, Result, RulesError};

static TABLES: Tables =
    Tables::new(|| sqlx::migrate!(), "_automation_migrations", &[("house_automations", "automation", "uuid")]);

/// Puts the table into the hub's database.
pub async fn furnish(home: &Home) -> Result<(), HomeError> {
    TABLES.furnish(home).await?;
    // The app lists them, and nobody looks for a piece of a program.
    home.leave_out_of_search(&[("house_automations", &["*"]), ("house_old_automations", &["*"])]).await
}

/// A version of an automation.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub(crate) struct Row {
    pub id: Uuid,
    pub automation: Uuid,
    pub file: String,
    pub name: String,
    pub about: String,
    pub code: String,
    pub why: String,
    pub is_on: bool,
    pub removed: bool,
    pub created_at: jiff_sqlx::Timestamp,
    pub made_by: Option<Uuid>,
    pub by_assistant: bool,
}

impl Row {
    /// One that isn't there yet.
    pub fn new(id: Uuid, file: String, name: String) -> Self {
        Self {
            id,
            automation: id,
            file,
            name,
            about: String::new(),
            code: String::new(),
            why: String::new(),
            is_on: true,
            removed: false,
            created_at: jiff_sqlx::Timestamp::from(jiff::Timestamp::now()),
            made_by: None,
            by_assistant: false,
        }
    }
}

/// The newest version of each, those that were there first in front. That is also the order in which they decide.
pub(crate) async fn list(home: &Home) -> Result<Vec<Row>> {
    let query = "select * from (
            select distinct on (automation) *, min(created_at) over (partition by automation) as first
            from house_automations order by automation, id desc
        ) newest where not removed order by first, automation";
    Ok(sqlx::query_as(query).fetch_all(&mut *home.connection().await?).await?)
}

/// The newest first. Those that say the same as the one before, such as after an undo, are there as well.
pub(crate) async fn versions(home: &Home, automation: Uuid) -> Result<Vec<Row>> {
    let query = "select * from house_automations where automation = $1 order by id desc limit 50";
    Ok(sqlx::query_as(query).bind(automation).fetch_all(&mut *home.connection().await?).await?)
}

/// Writes down a new version, and says which one it is. The id and the time are those of the database.
pub(crate) async fn save(home: &Home, new: &Row, by: Maker) -> Result<Uuid> {
    let query = "insert into house_automations (automation, file, name, about, code, why, is_on, removed, made_by, by_assistant)
        values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) returning id";
    let query = sqlx::query_scalar(query).bind(new.automation).bind(&new.file).bind(&new.name).bind(&new.about);
    let query =
        query.bind(&new.code).bind(&new.why).bind(new.is_on).bind(new.removed).bind(by.person).bind(by.assistant);
    Ok(query.fetch_one(&mut *home.connection().await?).await?)
}

/// Of which automation this is a version, if it is in this database.
pub(crate) async fn of(home: &Home, version: Uuid) -> Result<Option<Uuid>> {
    let query = sqlx::query_scalar("select automation from house_automations where id = $1");
    Ok(query.bind(version).fetch_optional(&mut *home.connection().await?).await?)
}

/// Whoever wanted it first. Nobody if the assistant did it for everyone.
pub(crate) async fn made_by(home: &Home, automation: Uuid) -> Result<Option<Uuid>> {
    let query = "select made_by from house_automations where automation = $1 order by id limit 1";
    let made_by = sqlx::query_scalar(query).bind(automation).fetch_optional(&mut *home.connection().await?).await?;
    Ok(made_by.flatten())
}

/// Makes an earlier version the newest one again.
pub(crate) async fn restore(home: &Home, version: Uuid, by: Maker) -> Result<()> {
    copy(&mut *home.connection().await?, version, "Restored an earlier version", by, false).await
}

/// Undoes the change that counts now: the version before is back, or the automation is gone if there was none.
pub(crate) async fn undo(home: &Home, automation: Uuid, version: Uuid, by: Maker) -> Result<()> {
    let mut connection = home.connection().await?;
    let mut tx = connection.begin().await?;
    // Nobody else can change it until this is done.
    let query = "select id, copy_of, removed from house_automations where automation = $1 order by id desc for update";
    let steps = Steps(sqlx::query_as(query).bind(automation).fetch_all(&mut *tx).await?);
    if steps.counts() != Some(version) {
        return Err(RulesError::Refused("It has been changed since then. Undo the newer change first.".into()));
    }
    let before = steps.before(version);
    copy(&mut tx, before.unwrap_or(version), "Undid the last change", by, before.is_none()).await?;
    Ok(tx.commit().await?)
}

async fn copy(connection: &mut PgConnection, from: Uuid, why: &str, by: Maker, is_gone: bool) -> Result<()> {
    let query = "insert into house_automations
            (automation, file, name, about, code, why, is_on, removed, made_by, by_assistant, copy_of)
        select automation, file, name, about, code, $2, is_on, removed or $5, $3, $4, coalesce(copy_of, id)
        from house_automations where id = $1";
    let query = sqlx::query(query).bind(from).bind(why).bind(by.person).bind(by.assistant).bind(is_gone);
    let done = query.execute(connection).await?;
    if done.rows_affected() == 0 { Err(RulesError::NotFound) } else { Ok(()) }
}

/// Files can't have the name of one that was there before, because devices and saved values belong to it.
pub(crate) async fn is_taken(home: &Home, file: &str) -> Result<bool> {
    let query = sqlx::query_scalar("select exists (select from house_automations where file = $1)");
    Ok(query.bind(file).fetch_one(&mut *home.connection().await?).await?)
}
