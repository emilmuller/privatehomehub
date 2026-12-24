//! What the AI wrote down for its later self: a small wiki that grows with everything it learns.
//!
//! The idea is Andrej Karpathy's "LLM wiki". Conversations and memories are the raw material. Pages hold what was made
//! of it, once and in the right place, link to each other, and get better over time. Some pages say what is known,
//! others are skills: how to do something, or how to behave. The AI changes them on its own, and every version is
//! kept so that people and the AI can go back. [`crate::tidy`] puts them in order.
//!
//! Skills only say what the AI should do. What it is able to do is decided in code, so no page can open anything.

use std::collections::BTreeSet;

use hub_home::Home;
use hub_index::Audience;
use hub_protocol::ai::{Page, PageKind, PageName, PageVersion};
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::{FromRow, PgConnection};
use uuid::Uuid;

use crate::{
    account::Account,
    books::Books,
    finds::{PAGES, page_id},
};

/// Replaces the hub's own text about how to behave.
pub const CHARACTER: &str = "character";

/// All pages that are always in mind have to fit into this many characters.
const MOST_ALWAYS: usize = 24_000;

/// Longer pages should become several.
pub const LONGEST: usize = 24_000;

#[derive(Debug, Clone, FromRow)]
pub struct Row {
    pub id: Uuid,
    pub name: String,
    pub about: String,
    pub text: String,
    kind: String,
    pub always: bool,
    pub why: String,
    pub removed: bool,
    /// Written by somebody who knew something private.
    pub private: bool,
    created_at: SqlTimestamp,
    #[sqlx(skip)]
    pub shared: bool,
}

impl Row {
    pub fn kind(&self) -> PageKind {
        if self.kind == "skill" { PageKind::Skill } else { PageKind::Knowledge }
    }
}

impl From<Row> for Page {
    fn from(row: Row) -> Self {
        Self {
            kind: row.kind(),
            links: links(&row.text).into_iter().collect(),
            name: PageName { name: row.name, shared: row.shared, private: row.private },
            about: row.about,
            text: row.text,
            always: row.always,
            changed_at: row.created_at.to_jiff(),
        }
    }
}

const OWN: &str = "id, name, about, text, kind, always, why, removed, private, created_at";
const SHARED: &str = "id, name, about, text, kind, always, why, removed, false as private, created_at";

fn newest(columns: &str, key: &str) -> sqlx::AssertSqlSafe<String> {
    sqlx::AssertSqlSafe(format!(
        "select * from (select distinct on ({key}) {columns} from pages order by {key}, id desc) p where not removed"
    ))
}

/// The current version of every page of one account.
pub async fn own(books: &Books) -> sqlx::Result<Vec<Row>> {
    sqlx::query_as(newest(OWN, "name, private")).fetch_all(&books.pool).await
}

/// And of those that everybody at home has.
pub async fn shared(home: &Home) -> anyhow::Result<Vec<Row>> {
    let shared: Vec<Row> = sqlx::query_as(newest(SHARED, "name")).fetch_all(&mut *home.connection().await?).await?;
    Ok(shared.into_iter().map(|page| Row { shared: true, ..page }).collect())
}

/// The current version of every page, by name.
pub async fn list(account: &Account) -> sqlx::Result<Vec<Row>> {
    let mut pages = own(&account.books).await?;
    // The AI can change this table like any other, and must not get stuck when it did.
    match shared(&account.home.home).await {
        Ok(shared) => pages.extend(shared),
        Err(error) => tracing::error!("The shared pages cannot be read: {error:#}"),
    }
    pages.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(pages)
}

/// What a conversation sees, one page per name. The person's own go before shared ones. A private one goes first in a
/// private conversation, and in others it only shows up when `all` is set and there is no open one.
pub fn seen(pages: &[Row], private: bool, all: bool) -> Vec<&Row> {
    let rank = |page: &Row| match (page.private, page.shared) {
        (true, _) if private => 0,
        (false, false) => 1,
        (false, true) => 2,
        (true, _) => 3,
    };
    let mut seen: Vec<&Row> = Vec::new();
    for page in pages.iter().filter(|page| private || all || !page.private) {
        match seen.iter_mut().find(|known| known.name == page.name) {
            Some(known) if rank(page) < rank(known) => *known = page,
            Some(_) => {}
            None => seen.push(page),
        }
    }
    seen
}

/// Newest first.
pub async fn versions(account: &Account, page: &PageName) -> anyhow::Result<Vec<PageVersion>> {
    let rows: Vec<Row> = if page.shared {
        let query = format!("select {SHARED} from pages where name = $1 order by id desc limit 100");
        let query = sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(&page.name);
        query.fetch_all(&mut *account.home.home.connection().await?).await?
    } else {
        let query = format!("select {OWN} from pages where name = $1 and private = $2 order by id desc limit 100");
        let query = sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(&page.name).bind(page.private);
        query.fetch_all(&account.books.pool).await?
    };
    let versions = rows.into_iter().map(|row| PageVersion {
        id: row.id,
        removed: row.removed,
        why: row.why.clone(),
        page: Row { shared: page.shared, ..row }.into(),
    });
    Ok(versions.collect())
}

pub struct Change {
    pub name: PageName,
    pub about: String,
    pub text: String,
    pub kind: PageKind,
    pub always: bool,
    pub why: String,
    pub removed: bool,
}

pub async fn save(account: &Account, change: Change) -> anyhow::Result<()> {
    let name = change.name.name.trim();
    anyhow::ensure!(!name.is_empty() && name.len() <= 80, "The name must have between 1 and 80 characters");
    anyhow::ensure!(!name.contains(['[', ']', '|', '\n']), "The name must not contain brackets, bars or line breaks");
    let size = change.text.len();
    anyhow::ensure!(size <= LONGEST, "The page would have {size} characters and only {LONGEST} fit. Split it");
    if change.always && !change.removed {
        let others = list(account).await?;
        let others = others.iter().filter(|other| other.always && other.name != name);
        let size = others.map(|other| other.text.len()).sum::<usize>() + size;
        anyhow::ensure!(
            size <= MOST_ALWAYS,
            "What is always in mind would have {size} characters and only {MOST_ALWAYS} fit. Shorten it, or let some \
             pages be looked up when they are needed"
        );
    }
    if change.name.shared {
        insert(&mut *account.home.home.connection().await?, &change).await?;
    } else {
        insert(&mut *account.books.pool.acquire().await?, &change).await?;
    }
    account.emit(hub_protocol::ai::AiEvent::PagesChanged);
    let id = page_id(name, change.name.private && !change.name.shared);
    if change.name.shared {
        account.hub.index.changed(PAGES, Audience::Home, [id]);
    } else {
        account.changed(PAGES, id);
    }
    Ok(())
}

async fn insert(connection: &mut PgConnection, change: &Change) -> sqlx::Result<()> {
    // Nothing private gets into the shared ones, so only the person's own have a mark for it.
    let marked = change.name.private && !change.name.shared;
    let (column, value) = if marked { (", private", ", true") } else { ("", "") };
    let statement = format!(
        "insert into pages (name, about, text, kind, always, why, removed{column})
         values ($1, $2, $3, $4, $5, $6, $7{value})"
    );
    sqlx::query(sqlx::AssertSqlSafe(statement))
        .bind(change.name.name.trim())
        .bind(change.about.trim())
        .bind(change.text.trim())
        .bind(match change.kind {
            PageKind::Knowledge => "knowledge",
            PageKind::Skill => "skill",
        })
        .bind(change.always)
        .bind(change.why.trim())
        .bind(change.removed)
        .execute(connection)
        .await?;
    Ok(())
}

/// Makes an earlier version the current one again. That is a change like any other.
pub async fn go_back(account: &Account, name: &PageName, version: Uuid) -> anyhow::Result<bool> {
    let known = versions(account, name).await?;
    let Some(earlier) = known.into_iter().find(|known| known.id == version) else { return Ok(false) };
    let why = format!("Went back to the version of {}", earlier.page.changed_at);
    let Page { name, about, text, kind, always, .. } = earlier.page;
    save(account, Change { name, about, text, kind, always, why, removed: earlier.removed }).await?;
    Ok(true)
}

/// Removes a page. Its history stays.
pub async fn remove(account: &Account, name: &PageName, why: String) -> anyhow::Result<bool> {
    let known = list(account).await?.into_iter().map(Page::from).find(|page| page.name == *name);
    let Some(Page { name, about, text, kind, always, .. }) = known else { return Ok(false) };
    save(account, Change { name, about, text, kind, always, why, removed: true }).await?;
    Ok(true)
}

/// What a text links to, written as `[[name]]` or `[[name|other words]]`.
pub fn links(text: &str) -> BTreeSet<String> {
    let starts = text.split("[[").skip(1);
    let inside = starts.filter_map(|rest| rest.split_once("]]").map(|(inside, _)| inside));
    let names = inside.map(|inside| inside.split('|').next().unwrap_or_default().trim());
    names.filter(|name| !name.is_empty() && name.len() <= 80 && !name.contains('\n')).map(str::to_owned).collect()
}

/// Pages that link to this one.
pub fn linked_from<'a>(pages: &[&'a Row], name: &str) -> Vec<&'a str> {
    let linking = pages.iter().filter(|page| page.name != name && links(&page.text).contains(name));
    linking.map(|page| page.name.as_str()).collect()
}

/// What is wrong with the pages as far as a program can tell.
pub fn faults(pages: &[&Row], is_known: impl Fn(&str) -> bool) -> Vec<String> {
    let mut faults = Vec::new();
    for page in pages.iter().filter(|page| !page.shared) {
        let missing: Vec<_> = links(&page.text)
            .into_iter()
            .filter(|link| !is_known(link) && !pages.iter().any(|other| other.name == *link))
            .collect();
        if !missing.is_empty() {
            faults.push(format!("“{}” links to pages that do not exist: {}", page.name, missing.join(", ")));
        }
        if page.kind() == PageKind::Knowledge && !page.always && linked_from(pages, &page.name).is_empty() {
            faults.push(format!("No page links to “{}”", page.name));
        }
        if page.text.len() > LONGEST / 2 {
            faults.push(format!("“{}” is getting long ({} characters)", page.name, page.text.len()));
        }
        if page.about.is_empty() {
            faults.push(format!("“{}” does not say what it is about", page.name));
        }
    }
    faults
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_found() {
        let text = "[[Emma]] plays with [[football club|the club]], see [[ ]] and [[unfinished\n and [single].";
        assert_eq!(links(text).into_iter().collect::<Vec<_>>(), ["Emma", "football club"]);
    }
}
