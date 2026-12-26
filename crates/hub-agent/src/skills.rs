//! What the AI has learned to do: how to do something well, and how to behave. It writes and improves its skills on its
//! own, and every version is kept so that people and the AI can go back. What it knows is in the wiki instead, where every
//! line needs a source.
//!
//! Skills only say what the AI should do. What it is able to do is decided in code, so no skill can open anything.

use hub_home::Home;
use hub_index::Audience;
use hub_protocol::ai::{AiEvent, Skill, SkillName, SkillVersion};
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::{FromRow, PgConnection};
use uuid::Uuid;

use crate::{
    account::Account,
    books::Books,
    finds::{SKILLS, skill_id},
};

/// Replaces the hub's own text about how to behave.
pub const CHARACTER: &str = "character";

/// All skills that are always in mind have to fit into this many characters.
const MOST_ALWAYS: usize = 24_000;

/// A longer one should become several.
pub const LONGEST: usize = 24_000;

#[derive(Debug, Clone, FromRow)]
pub struct Row {
    pub id: Uuid,
    pub name: String,
    pub about: String,
    pub text: String,
    pub always: bool,
    pub why: String,
    pub removed: bool,
    /// Written by somebody who knew something private.
    pub private: bool,
    created_at: SqlTimestamp,
    learned_in: Option<Uuid>,
    #[sqlx(skip)]
    pub shared: bool,
}

impl From<Row> for Skill {
    fn from(row: Row) -> Self {
        Self {
            name: SkillName { name: row.name, shared: row.shared, private: row.private },
            about: row.about,
            text: row.text,
            always: row.always,
            changed_at: row.created_at.to_jiff(),
        }
    }
}

const OWN: &str = "id, name, about, text, always, why, removed, private, created_at, learned_in";
/// A conversation is somebody's own, so the others do not hear which one it was.
const SHARED: &str =
    "id, name, about, text, always, why, removed, false as private, created_at, null::uuid as learned_in";

fn newest(columns: &str, key: &str) -> sqlx::AssertSqlSafe<String> {
    sqlx::AssertSqlSafe(format!(
        "select * from (select distinct on ({key}) {columns} from skills order by {key}, id desc) p where not removed"
    ))
}

/// The current version of every skill of one account.
pub async fn own(books: &Books) -> sqlx::Result<Vec<Row>> {
    sqlx::query_as(newest(OWN, "name, private")).fetch_all(&books.pool).await
}

/// And of those that everybody at home has.
pub async fn shared(home: &Home) -> anyhow::Result<Vec<Row>> {
    let shared: Vec<Row> = sqlx::query_as(newest(SHARED, "name")).fetch_all(&mut *home.connection().await?).await?;
    Ok(shared.into_iter().map(|skill| Row { shared: true, ..skill }).collect())
}

/// The current version of every skill, by name.
pub async fn list(account: &Account) -> sqlx::Result<Vec<Row>> {
    let mut skills = own(&account.books).await?;
    // The AI can change this table like any other, and must not get stuck when it did.
    match shared(&account.home.home).await {
        Ok(shared) => skills.extend(shared),
        Err(error) => tracing::error!("The shared skills cannot be read: {error:#}"),
    }
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(skills)
}

/// What a conversation sees, one skill per name. The person's own go before shared ones. A private one goes first in a
/// private conversation, and in others it only shows up when `all` is set and there is no open one.
pub fn seen(skills: &[Row], private: bool, all: bool) -> Vec<&Row> {
    let rank = |skill: &Row| match (skill.private, skill.shared) {
        (true, _) if private => 0,
        (false, false) => 1,
        (false, true) => 2,
        (true, _) => 3,
    };
    let mut seen: Vec<&Row> = Vec::new();
    for skill in skills.iter().filter(|skill| private || all || !skill.private) {
        match seen.iter_mut().find(|known| known.name == skill.name) {
            Some(known) if rank(skill) < rank(known) => *known = skill,
            Some(_) => {}
            None => seen.push(skill),
        }
    }
    seen
}

/// Newest first.
pub async fn versions(account: &Account, skill: &SkillName) -> anyhow::Result<Vec<SkillVersion>> {
    let rows: Vec<Row> = if skill.shared {
        let query = format!("select {SHARED} from skills where name = $1 order by id desc limit 100");
        let query = sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(&skill.name);
        query.fetch_all(&mut *account.home.home.connection().await?).await?
    } else {
        let query = format!("select {OWN} from skills where name = $1 and private = $2 order by id desc limit 100");
        let query = sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(&skill.name).bind(skill.private);
        query.fetch_all(&account.books.pool).await?
    };
    let versions = rows.into_iter().map(|row| SkillVersion {
        id: row.id,
        removed: row.removed,
        why: row.why.clone(),
        learned_in: row.learned_in,
        skill: Row { shared: skill.shared, ..row }.into(),
    });
    Ok(versions.collect())
}

pub struct Change {
    pub name: SkillName,
    pub about: String,
    pub text: String,
    pub always: bool,
    pub why: String,
    pub removed: bool,
    pub learned_in: Option<Uuid>,
}

pub async fn save(account: &Account, change: Change) -> anyhow::Result<()> {
    let name = change.name.name.trim();
    anyhow::ensure!(!name.is_empty() && name.len() <= 80, "The name must have between 1 and 80 characters");
    anyhow::ensure!(!name.contains(['[', ']', '|', '\n']), "The name must not contain brackets, bars or line breaks");
    let size = change.text.len();
    anyhow::ensure!(size <= LONGEST, "It would have {size} characters and only {LONGEST} fit. Split it");
    if change.always && !change.removed {
        let others = list(account).await?;
        let others = others.iter().filter(|other| other.always && other.name != name);
        let size = others.map(|other| other.text.len()).sum::<usize>() + size;
        anyhow::ensure!(
            size <= MOST_ALWAYS,
            "What is always in mind would have {size} characters and only {MOST_ALWAYS} fit. Shorten it, or let some \
             skills be looked up when they are needed"
        );
    }
    if change.name.shared {
        insert(&mut *account.home.home.connection().await?, &change).await?;
    } else {
        insert(&mut *account.books.pool.acquire().await?, &change).await?;
    }
    account.emit(AiEvent::SkillsChanged);
    let id = skill_id(name, change.name.private && !change.name.shared);
    if change.name.shared {
        account.hub.index.changed(SKILLS, Audience::Home, [id]);
    } else {
        account.changed(SKILLS, id);
    }
    Ok(())
}

async fn insert(connection: &mut PgConnection, change: &Change) -> sqlx::Result<()> {
    // Nothing private gets into the shared ones, so only the person's own say more about where they come from.
    let is_own = !change.name.shared;
    let (columns, values) = if is_own { (", private, learned_in", ", $7, $8") } else { ("", "") };
    let statement = format!(
        "insert into skills (name, about, text, always, why, removed{columns})
         values ($1, $2, $3, $4, $5, $6{values})"
    );
    let mut query = sqlx::query(sqlx::AssertSqlSafe(statement))
        .bind(change.name.name.trim())
        .bind(change.about.trim())
        .bind(change.text.trim())
        .bind(change.always)
        .bind(change.why.trim())
        .bind(change.removed);
    if is_own {
        query = query.bind(change.name.private).bind(change.learned_in);
    }
    query.execute(connection).await?;
    Ok(())
}

/// Makes an earlier version the current one again. That is a change like any other.
pub async fn go_back(account: &Account, name: &SkillName, version: Uuid) -> anyhow::Result<bool> {
    let known = versions(account, name).await?;
    let Some(earlier) = known.into_iter().find(|known| known.id == version) else { return Ok(false) };
    let why = format!("Restored the version from {}", earlier.skill.changed_at);
    let Skill { name, about, text, always, .. } = earlier.skill;
    save(account, Change { name, about, text, always, why, removed: earlier.removed, learned_in: None }).await?;
    Ok(true)
}

/// Removes a skill. Its history stays.
pub async fn remove(account: &Account, name: &SkillName, why: String) -> anyhow::Result<bool> {
    let known = list(account).await?.into_iter().map(Skill::from).find(|skill| skill.name == *name);
    let Some(Skill { name, about, text, always, .. }) = known else { return Ok(false) };
    save(account, Change { name, about, text, always, why, removed: true, learned_in: None }).await?;
    Ok(true)
}
