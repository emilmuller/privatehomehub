//! How the AI improves itself. A skill is a text the AI wrote for its later self: how to do something, or how to
//! behave. It changes them on its own, and every version is kept so that people and the AI can go back.
//!
//! Skills only say what the AI should do. What it is able to do is decided in code, so no skill can open anything.

use hub_protocol::ai::{Skill, SkillVersion};
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::{FromRow, PgConnection};
use uuid::Uuid;

use crate::account::Account;

/// Replaces the hub's own text about how to behave.
pub const CHARACTER: &str = "character";

/// All skills that are always in mind have to fit into this many characters.
const MOST_ALWAYS: usize = 24_000;

#[derive(Debug, Clone, FromRow)]
pub struct Row {
    id: Uuid,
    pub name: String,
    pub about: String,
    pub instructions: String,
    pub always: bool,
    pub removed: bool,
    /// Written by somebody who knew something private.
    pub private: bool,
    created_at: SqlTimestamp,
    #[sqlx(skip)]
    pub shared: bool,
}

impl From<Row> for Skill {
    fn from(row: Row) -> Self {
        Self {
            name: row.name,
            about: row.about,
            instructions: row.instructions,
            always: row.always,
            shared: row.shared,
            changed_at: row.created_at.to_jiff(),
        }
    }
}

const OWN: &str = "id, name, about, instructions, always, removed, private, created_at";
const SHARED: &str = "id, name, about, instructions, always, removed, false as private, created_at";

/// The current version of every skill. One of the person goes before a shared one with the same name.
pub async fn list(account: &Account) -> sqlx::Result<Vec<Row>> {
    let newest = |columns| {
        format!(
            "select * from (select distinct on (name) {columns} from skills order by name, id desc) s where not removed"
        )
    };
    let mut skills: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(newest(OWN))).fetch_all(&account.books.pool).await?;
    // The AI can change this table like any other, and must not get stuck when it did.
    let shared: sqlx::Result<Vec<Row>> = async {
        let mut home =
            account.home.home.connection().await.map_err(|error| sqlx::Error::Protocol(error.to_string()))?;
        sqlx::query_as(sqlx::AssertSqlSafe(newest(SHARED))).fetch_all(&mut *home).await
    }
    .await;
    match shared {
        Ok(shared) => {
            for skill in shared {
                if !skills.iter().any(|own| own.name == skill.name) {
                    skills.push(Row { shared: true, ..skill });
                }
            }
        }
        Err(error) => tracing::error!("The shared skills cannot be read: {error}"),
    }
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(skills)
}

/// Newest first.
pub async fn versions(account: &Account, name: &str, shared: bool) -> anyhow::Result<Vec<SkillVersion>> {
    let columns = if shared { SHARED } else { OWN };
    let query = format!("select {columns} from skills where name = $1 order by id desc limit 100");
    let query = sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(name);
    let rows: Vec<Row> = if shared {
        query.fetch_all(&mut *account.home.home.connection().await?).await?
    } else {
        query.fetch_all(&account.books.pool).await?
    };
    Ok(rows
        .into_iter()
        .map(|row| SkillVersion { id: row.id, removed: row.removed, skill: Row { shared, ..row }.into() })
        .collect())
}

pub struct Change {
    pub name: String,
    pub about: String,
    pub instructions: String,
    pub always: bool,
    pub removed: bool,
    pub shared: bool,
    pub private: bool,
}

pub async fn save(account: &Account, change: Change) -> anyhow::Result<()> {
    let name = change.name.trim();
    anyhow::ensure!(!name.is_empty() && name.len() <= 80, "The name must have between 1 and 80 characters");
    if change.always && !change.removed {
        let others = list(account).await?;
        let others = others.iter().filter(|other| other.always && other.name != name);
        let size = others.map(|other| other.instructions.len()).sum::<usize>() + change.instructions.len();
        anyhow::ensure!(
            size <= MOST_ALWAYS,
            "What is always in mind would have {size} characters and only {MOST_ALWAYS} fit. Shorten it, or let some \
             skills be looked up when they are needed"
        );
    }
    if change.shared {
        insert(&mut *account.home.home.connection().await?, name, &change).await?;
    } else {
        insert(&mut *account.books.pool.acquire().await?, name, &change).await?;
    }
    account.emit(hub_protocol::ai::AiEvent::SkillsChanged);
    Ok(())
}

async fn insert(connection: &mut PgConnection, name: &str, change: &Change) -> sqlx::Result<()> {
    // Nothing private gets into the shared ones, so only the person's own have a mark for it.
    let marked = change.private && !change.shared;
    let (column, value) = if marked { (", private", ", true") } else { ("", "") };
    let statement = format!(
        "insert into skills (name, about, instructions, always, removed{column}) values ($1, $2, $3, $4, $5{value})"
    );
    sqlx::query(sqlx::AssertSqlSafe(statement))
        .bind(name)
        .bind(change.about.trim())
        .bind(change.instructions.trim())
        .bind(change.always)
        .bind(change.removed)
        .execute(connection)
        .await?;
    Ok(())
}

/// Makes an earlier version the current one again. That is a change like any other.
pub async fn go_back(account: &Account, name: &str, shared: bool, version: Uuid) -> anyhow::Result<bool> {
    let known = versions(account, name, shared).await?;
    let Some(earlier) = known.into_iter().find(|known| known.id == version) else { return Ok(false) };
    let private = if shared {
        false
    } else {
        sqlx::query_scalar("select private from skills where id = $1")
            .bind(version)
            .fetch_one(&account.books.pool)
            .await?
    };
    let Skill { name, about, instructions, always, .. } = earlier.skill;
    save(account, Change { name, about, instructions, always, removed: earlier.removed, shared, private }).await?;
    Ok(true)
}

/// Removes a skill. Its history stays.
pub async fn forget(account: &Account, name: &str, shared: bool) -> anyhow::Result<bool> {
    let Some(skill) = list(account).await?.into_iter().find(|skill| skill.name == name && skill.shared == shared)
    else {
        return Ok(false);
    };
    let Row { name, about, instructions, always, private, .. } = skill;
    save(account, Change { name, about, instructions, always, removed: true, shared, private }).await?;
    Ok(true)
}
