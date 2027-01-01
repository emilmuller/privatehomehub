//! Changing a page, one after the other.
//!
//! A [`Draft`] holds the page, so whoever wants to change it at the same time waits until this one is through and then sees
//! what came of it. Nothing is written over: lines end, and others begin.

use std::collections::HashMap;

use hub_home::Doer;
use hub_protocol::{Audience, wiki::private_lines};
use jiff::civil::Date;
use jiff_sqlx::ToSqlx;
use sqlx::{PgConnection, PgPool, Postgres, Transaction, types::Json};
use uuid::Uuid;

use crate::{
    PAGES, Person, Result, Wiki, WikiError,
    page::{Cited, Cover, LINE, Line, PAGE, PageRow, known_as},
    place::between,
    refused,
};

const LONGEST_NAME: usize = 120;
const LONGEST_FOLDER: usize = 240;
const LONGEST_LINE: usize = 10_000;
pub(crate) const MOST_LINES: usize = 2000;

pub(crate) struct Draft {
    pub tx: Transaction<'static, Postgres>,
    pub page: PageRow,
    /// As they are by now, in their order.
    pub lines: Vec<Line>,
    /// The version that this will be.
    version: i32,
    /// The number of the next line.
    next: i32,
    is_changed: bool,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct NewLine {
    pub text: String,
    pub gap: bool,
    pub about: bool,
    pub by: Option<Person>,
    pub private: bool,
    pub cites: Vec<Cited>,
    pub instead_of: Option<Uuid>,
    pub against: Option<Uuid>,
    pub check_on: Option<Date>,
}

/// The reason for a change, for the history.
#[derive(Default)]
pub(crate) struct Why<'a> {
    pub says: &'a str,
    pub private: bool,
    /// What the reason may tell about. When one of these is taken away, so is the reason.
    pub sources: &'a [Uuid],
    pub kind: Kind,
}

/// What an edit is for Activity.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Kind {
    #[default]
    Change,
    /// The page came from other people.
    Move,
    /// It only undoes another one, or does that again. The other one says so.
    Undo,
}

/// What a page is called, without anything that would make a link to it end too early.
pub(crate) fn name_of(name: &str) -> Result<String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return Err(refused("The page needs a name"));
    }
    if name.len() > LONGEST_NAME || name.contains(['[', ']', '|']) {
        return Err(refused("The name of a page has to be short, without brackets and bars"));
    }
    Ok(name)
}

/// `House / Kitchen/` is `House/Kitchen`.
pub(crate) fn folder_of(folder: &str) -> Result<String> {
    let steps = folder.split('/').map(|step| step.split_whitespace().collect::<Vec<_>>().join(" "));
    let folder = steps.filter(|step| !step.is_empty()).collect::<Vec<_>>().join("/");
    if folder.len() > LONGEST_FOLDER { Err(refused("The name of the folder is too long")) } else { Ok(folder) }
}

/// Takes out a page with all versions and with what is only there for it. What was kept from talks is not touched.
pub(crate) async fn without_trace(tx: &mut PgConnection, page: Uuid) -> Result<()> {
    let sources: Vec<Uuid> = sqlx::query_scalar(
        "select source from line_sources s join lines l on l.id = s.line where l.page = $1
         union select source from edit_sources where page = $1",
    )
    .bind(page)
    .fetch_all(&mut *tx)
    .await?;
    for gone in ["delete from questions where page = $1", "delete from pages where id = $1"] {
        sqlx::query(gone).bind(page).execute(&mut *tx).await?;
    }
    sqlx::query(
        "delete from sources s where id = any($1) and kind <> 'memo'
             and not exists (select from line_sources where source = s.id)
             and not exists (select from questions where source = s.id)",
    )
    .bind(sources)
    .execute(tx)
    .await?;
    Ok(())
}

impl Draft {
    /// Waits until nobody else is changing the page.
    pub async fn of(pool: &PgPool, page: Uuid) -> Result<Self> {
        Self::in_a(pool.begin().await?, page).await
    }

    /// The same for one that was taken away.
    pub async fn of_former(pool: &PgPool, page: Uuid) -> Result<Self> {
        let mut tx = pool.begin().await?;
        // One that others see now is not gone, only somewhere else.
        let back = "update pages set gone_at = null where id = $1 and gone_at is not null and moved_to is null";
        let back = sqlx::query(back);
        if let Err(error) = back.bind(page).execute(&mut *tx).await {
            return Err(refuse_twice(error, "Another page already has this name"));
        }
        Self::in_a(tx, page).await
    }

    /// A page that comes from another wiki. It can have been here before, and after an interruption it can still be here.
    pub async fn arriving(pool: &PgPool, page: &PageRow) -> Result<Self> {
        let mut tx = pool.begin().await?;
        let arrived = sqlx::query(
            "insert into pages (id, folder, name, known_as, former, always, added_by, applies_to, origin, numbered)
             values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
             on conflict (id) do update set gone_at = null, moved_to = null, folder = excluded.folder,
                 name = excluded.name, known_as = excluded.known_as, former = excluded.former,
                 always = excluded.always, added_by = excluded.added_by, applies_to = excluded.applies_to,
                 origin = excluded.origin, numbered = greatest(pages.numbered, excluded.numbered)",
        )
        .bind(page.id)
        .bind(&page.cover.folder)
        .bind(&page.cover.name)
        .bind(&page.known_as)
        .bind(&page.former)
        .bind(page.cover.always)
        .bind(page.added_by)
        .bind(page.cover.applies_to().map(|applies_to| applies_to.to_string()))
        .bind(&page.cover.origin)
        .bind(page.numbered)
        .execute(&mut *tx)
        .await;
        if let Err(error) = arrived {
            let name = &page.cover.name;
            let twice =
                format!("The people you chose already have a page called “{name}”. Rename one of the two first");
            return Err(refuse_twice(error, &twice));
        }
        Self::in_a(tx, page.id).await
    }

    async fn in_a(mut tx: Transaction<'static, Postgres>, page: Uuid) -> Result<Self> {
        let query = format!("select {PAGE} from pages where id = $1 and gone_at is null for update");
        let page: Option<PageRow> =
            sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(page).fetch_optional(&mut *tx).await?;
        let page = page.ok_or(WikiError::NotFound)?;
        let query =
            format!("select {LINE} from lines where page = $1 and gone_in is null order by about desc, place, number");
        let lines = sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(page.id).fetch_all(&mut *tx).await?;
        Ok(Self { tx, version: page.version + 1, next: page.numbered + 1, page, lines, is_changed: false })
    }

    /// `added_by` is the account of whoever adds it, also with the help of the AI.
    pub async fn new(pool: &PgPool, cover: &Cover, added_by: Option<Uuid>) -> Result<Self> {
        let (folder, name) = (folder_of(&cover.folder)?, name_of(&cover.name)?);
        let mut tx = pool.begin().await?;
        // If somebody makes one with the same name right now, this waits for them.
        let query = format!(
            "insert into pages (id, folder, name, known_as, always, added_by, applies_to, origin)
             values ($1, $2, $3, $4, $5, $6, $7, $8)
             on conflict (known_as) where gone_at is null do nothing returning {PAGE}"
        );
        let page: sqlx::Result<Option<PageRow>> = sqlx::query_as(sqlx::AssertSqlSafe(query))
            .bind(Uuid::now_v7())
            .bind(folder)
            .bind(&name)
            .bind(known_as(&name))
            .bind(cover.always)
            .bind(added_by)
            .bind(cover.applies_to().map(|applies_to| applies_to.to_string()))
            .bind(&cover.origin)
            .fetch_optional(&mut *tx)
            .await;
        let page = page.map_err(|error| refuse_twice(error, &exists(&name)))?.ok_or_else(|| refused(exists(&name)))?;
        Ok(Self { tx, page, lines: Vec::new(), version: 1, next: 1, is_changed: false })
    }

    pub fn version(&self) -> i32 {
        self.version
    }

    pub fn line(&self, id: Uuid) -> Option<&Line> {
        self.lines.iter().find(|line| line.id == id)
    }

    /// Whether anything will be different.
    pub fn is_changed(&self) -> bool {
        self.is_changed
    }

    /// Something besides the lines will be.
    pub fn has_changed(&mut self) {
        self.is_changed = true;
    }

    /// Whether it came with this change.
    pub fn is_new(&self, line: &Line) -> bool {
        line.made_in == self.version
    }

    pub fn about(&self) -> Option<&Line> {
        self.lines.iter().find(|line| line.about)
    }

    /// A place right after this one, or in front of everything.
    pub fn place_after(&self, place: Option<&str>) -> String {
        let places = self.lines.iter().filter(|line| !line.about).map(|line| line.place.as_str());
        let next = places.filter(|other| place.is_none_or(|place| *other > place)).min();
        between(place, next)
    }

    pub fn last_place(&self) -> Option<&str> {
        self.lines.iter().filter(|line| !line.about).map(|line| line.place.as_str()).max()
    }

    /// Which line stands now where this one was, if somebody has changed it since.
    pub async fn successors(&mut self) -> Result<HashMap<Uuid, Uuid>> {
        let before: Vec<(Uuid, Uuid)> =
            sqlx::query_as("select id, instead_of from lines where page = $1 and instead_of is not null")
                .bind(self.page.id)
                .fetch_all(&mut *self.tx)
                .await?;
        let before: HashMap<Uuid, Uuid> = before.into_iter().collect();
        let mut successors = HashMap::new();
        for line in &self.lines {
            let mut earlier = line.id;
            // A line is always newer than the one it stands for, so this ends.
            while let Some(before) = before.get(&earlier) {
                earlier = *before;
                successors.insert(earlier, line.id);
            }
        }
        Ok(successors)
    }

    pub async fn add(&mut self, place: String, new: NewLine) -> Result<i32> {
        if new.text.len() > LONGEST_LINE {
            return Err(refused("One of the lines is too long. Split it, or keep it as a file"));
        }
        let (number, id) = (self.next, Uuid::now_v7());
        let (by_person, by_name) = new.by.map(|by| (by.id, by.name)).unzip();
        let query = format!(
            "insert into lines (id, page, number, place, about, text, gap, by_person, by_name, private, made_in,
                                instead_of, against, check_on)
             values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14) returning {LINE}"
        );
        let mut line: Line = sqlx::query_as(sqlx::AssertSqlSafe(query))
            .bind(id)
            .bind(self.page.id)
            .bind(number)
            .bind(&place)
            .bind(new.about)
            .bind(&new.text)
            .bind(new.gap)
            .bind(by_person)
            .bind(by_name.unwrap_or_default())
            .bind(new.private)
            .bind(self.version)
            .bind(new.instead_of)
            .bind(new.against)
            .bind(new.check_on.map(ToSqlx::to_sqlx))
            .fetch_one(&mut *self.tx)
            .await?;
        for (nth, cite) in new.cites.iter().enumerate() {
            sqlx::query(
                "insert into line_sources (line, source, quote, version, nth) values ($1, $2, $3, $4, $5)
                 on conflict do nothing",
            )
            .bind(id)
            .bind(cite.source)
            .bind(cite.quote.trim())
            .bind(cite.version)
            .bind(nth as i16)
            .execute(&mut *self.tx)
            .await?;
        }
        line.cites = Json(new.cites);
        if let Some(before) = new.instead_of {
            // Whatever says something else than the earlier line has to be looked at next to this one.
            sqlx::query("update lines set against = $1 where against = $2 and gone_in is null")
                .bind(id)
                .bind(before)
                .execute(&mut *self.tx)
                .await?;
        }
        let at = self.lines.partition_point(|other| (!other.about, &other.place) < (!line.about, &line.place));
        self.lines.insert(at, line);
        (self.next, self.is_changed) = (self.next + 1, true);
        Ok(number)
    }

    pub async fn end(&mut self, line: Uuid) -> Result<()> {
        sqlx::query("update lines set gone_in = $1 where id = $2")
            .bind(self.version)
            .bind(line)
            .execute(&mut *self.tx)
            .await?;
        self.lines.retain(|other| other.id != line);
        self.is_changed = true;
        Ok(())
    }

    /// A link to the earlier name still leads here.
    pub async fn cover_with(&mut self, mut cover: Cover) -> Result<()> {
        (cover.folder, cover.name) = (folder_of(&cover.folder)?, name_of(&cover.name)?);
        if cover == self.page.cover {
            return Ok(());
        }
        let known_as = known_as(&cover.name);
        let mut former = self.page.former.clone();
        if known_as != self.page.known_as {
            former.retain(|former| *former != known_as);
            former.push(self.page.known_as.clone());
        }
        let query = format!(
            "update pages set folder = $1, name = $2, known_as = $3, former = $4, always = $5, applies_to = $6,
                 origin = $7
             where id = $8 returning {PAGE}"
        );
        let covered = sqlx::query_as(sqlx::AssertSqlSafe(query))
            .bind(&cover.folder)
            .bind(&cover.name)
            .bind(known_as)
            .bind(former)
            .bind(cover.always)
            .bind(cover.applies_to().map(|applies_to| applies_to.to_string()))
            .bind(&cover.origin)
            .bind(self.page.id)
            .fetch_one(&mut *self.tx)
            .await;
        self.page = covered.map_err(|error| refuse_twice(error, &exists(&cover.name)))?;
        self.is_changed = true;
        Ok(())
    }

    /// Ends the lines and the files. All of them stay in the earlier versions.
    async fn end_everything(&mut self) -> Result<()> {
        for kept in ["lines", "page_files"] {
            let query = format!("update {kept} set gone_in = $1 where page = $2 and gone_in is null");
            let query = sqlx::query(sqlx::AssertSqlSafe(query)).bind(self.version).bind(self.page.id);
            query.execute(&mut *self.tx).await?;
        }
        Ok(())
    }

    /// Takes the whole page away. Its versions stay, so it can be brought back.
    pub async fn end_all(&mut self) -> Result<()> {
        self.end_everything().await?;
        sqlx::query("update pages set gone_at = now() where id = $1").bind(self.page.id).execute(&mut *self.tx).await?;
        self.lines.clear();
        self.is_changed = true;
        Ok(())
    }

    /// The lines of earlier versions, the last ones first.
    pub async fn former_lines(&mut self) -> Result<Vec<Line>> {
        let query = format!(
            "select {LINE} from lines where page = $1 and gone_in is not null order by gone_in desc, number desc"
        );
        Ok(sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(self.page.id).fetch_all(&mut *self.tx).await?)
    }

    /// The first of two lines says something else than the other.
    pub async fn set_against(&mut self, line: Uuid, other: Uuid) -> Result<()> {
        let query = sqlx::query("update lines set against = $1 where id = $2");
        query.bind(other).bind(line).execute(&mut *self.tx).await?;
        Ok(())
    }

    /// The page goes to these people. Its versions stay here, for whoever could see them before.
    pub async fn leave_for(mut self, audience: Audience) -> Result<()> {
        self.end_everything().await?;
        sqlx::query("update pages set gone_at = now(), moved_to = $1, version = $2 where id = $3")
            .bind(audience.to_string())
            .bind(self.version)
            .bind(self.page.id)
            .execute(&mut *self.tx)
            .await?;
        Ok(self.tx.commit().await?)
    }

    /// The page goes, and nobody here finds any trace of it.
    pub async fn leave_nothing(mut self) -> Result<()> {
        without_trace(&mut self.tx, self.page.id).await?;
        Ok(self.tx.commit().await?)
    }

    /// Makes it so for everybody, and says which version it is now. If nothing is different, there is no new one.
    pub async fn finish(mut self, wiki: &Wiki, by: Option<&Person>, why: Why<'_>) -> Result<i32> {
        if !self.is_changed {
            return Ok(self.version - 1);
        }
        self.follow_pictures().await?;
        if self.lines.len() > MOST_LINES {
            return Err(refused("The page is too long. Split it into several pages that link to each other"));
        }
        sqlx::query("update pages set version = $1, numbered = $2 where id = $3")
            .bind(self.version)
            .bind(self.next - 1)
            .bind(self.page.id)
            .execute(&mut *self.tx)
            .await?;
        let doer = Doer::now();
        // What the hub does by itself is no change that anybody made.
        let change = (why.kind != Kind::Undo && (by.is_some() || doer.is_some())).then(Doer::change);
        sqlx::query(
            "insert into edits (page, version, folder, name, always, by_person, by_name, why, private, applies_to, change,
                                person, is_assistant, is_move, origin)
             values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)",
        )
        .bind(self.page.id)
        .bind(self.version)
        .bind(&self.page.cover.folder)
        .bind(&self.page.cover.name)
        .bind(self.page.cover.always)
        .bind(by.map(|by| by.id))
        .bind(by.map_or("", |by| &by.name))
        .bind(why.says.trim())
        .bind(why.private && !wiki.is_shared)
        .bind(self.page.cover.applies_to().map(|applies_to| applies_to.to_string()))
        .bind(change)
        .bind(doer.as_ref().and_then(|doer| doer.person))
        .bind(doer.is_some_and(|doer| doer.is_assistant))
        .bind(why.kind == Kind::Move)
        .bind(&self.page.cover.origin)
        .execute(&mut *self.tx)
        .await?;
        sqlx::query(
            "insert into edit_sources select $1, $2, source from unnest($3::uuid[]) source on conflict do nothing",
        )
        .bind(self.page.id)
        .bind(self.version)
        .bind(why.sources)
        .execute(&mut *self.tx)
        .await?;
        self.tx.commit().await?;
        wiki.all.changed(wiki.audience, PAGES, [self.page.id, private_lines(self.page.id)]);
        Ok(self.version)
    }
}

/// Two pages cannot have the same name, or say what the AI should do about the same.
fn refuse_twice(error: sqlx::Error, has_this_name: &str) -> WikiError {
    match error.as_database_error() {
        Some(twice) if twice.constraint() == Some(TOPIC) => {
            refused("Another page already has the instructions for this")
        }
        Some(twice) if twice.is_unique_violation() => refused(has_this_name),
        _ => error.into(),
    }
}

/// What the database calls the rule that every topic has one page.
const TOPIC: &str = "pages_topic";

fn exists(name: &str) -> String {
    format!("A page “{name}” already exists")
}
