//! Papers in the private database of one person.

use hub_home::{Home, HomeConnection, Part};
use hub_protocol::{
    notices::Thing,
    papers::{PaperState, ProposalState, Suggested},
};
use jiff::{Timestamp, civil::Date};
use jiff_sqlx::ToSqlx;
use sqlx::{AssertSqlSafe, Connection, migrate::Migrator, types::Json};
use uuid::Uuid;

use crate::{Result, understand::Understood};

const NEEDED: &[Part] = &[
    ("papers", "id", "uuid"),
    ("papers", "files", "ARRAY"),
    ("papers", "state", "text"),
    ("papers", "problem", "text"),
    ("papers", "sender", "text"),
    ("papers", "summary", "text"),
    ("papers", "content", "text"),
    ("papers", "written", "date"),
    ("papers", "added_at", "timestamp with time zone"),
    ("papers", "place", "jsonb"),
    ("paper_proposals", "id", "uuid"),
    ("paper_proposals", "paper_id", "uuid"),
    ("paper_proposals", "what", "jsonb"),
    ("paper_proposals", "quote", "text"),
    ("paper_proposals", "doubt", "text"),
    ("paper_proposals", "state", "text"),
    ("paper_proposals", "thing", "uuid"),
];

static MIGRATIONS: Migrator = sqlx::migrate!();
/// Which of them this database has had.
const DONE: &str = "_paper_migrations";
/// Nobody scrolls further back than this. Search finds the rest.
const MOST: i64 = 200;

pub struct Store(Home);

#[derive(sqlx::FromRow)]
pub struct PaperRow {
    pub id: Uuid,
    pub title: String,
    pub files: Vec<Uuid>,
    state: String,
    problem: Option<String>,
    pub sender: String,
    pub summary: String,
    written: Option<jiff_sqlx::Date>,
    added_at: jiff_sqlx::Timestamp,
    pub place: Option<Json<Thing>>,
}

impl PaperRow {
    pub fn state(&self) -> PaperState {
        match self.state.as_str() {
            "read" => PaperState::Read,
            "failed" => PaperState::Failed { reason: self.problem.clone().unwrap_or_default() },
            _ => PaperState::Reading,
        }
    }

    pub fn written(&self) -> Option<Date> {
        self.written.map(|date| date.to_jiff())
    }

    pub fn added_at(&self) -> Timestamp {
        self.added_at.to_jiff()
    }
}

#[derive(sqlx::FromRow)]
pub struct ProposalRow {
    pub id: Uuid,
    pub paper_id: Uuid,
    pub what: Json<Suggested>,
    pub quote: String,
    pub doubt: Option<String>,
    state: String,
    thing: Option<Uuid>,
}

impl ProposalRow {
    pub fn state(&self) -> ProposalState {
        match (self.state.as_str(), self.thing) {
            ("added", Some(thing)) => ProposalState::Added { thing },
            ("dismissed", _) => ProposalState::Dismissed,
            _ => ProposalState::Waiting,
        }
    }

    /// The task that came of it.
    pub fn task(&self) -> Option<Uuid> {
        match (self.state(), &self.what.0) {
            (ProposalState::Added { thing }, Suggested::Task(_)) => Some(thing),
            _ => None,
        }
    }

    /// Whether somebody still has to decide, and has not just done so.
    pub fn is_open(&self) -> bool {
        self.state == "waiting"
    }
}

macro_rules! papers {
    ($rest:literal) => {
        concat!(
            "select p.id, e.name as title, p.files, p.state, p.problem, p.sender, p.summary, p.written, p.added_at,
                    p.place
             from papers p join entities e on e.id = p.id ",
            $rest
        )
    };
}

impl Store {
    /// Gets the database ready. Cheap after the first time, so it is done for every request: going back to an old
    /// restore point can take the tables away while the hub runs.
    pub async fn open(home: Home) -> Result<Self> {
        /// Only one at a time, so that nobody sees half of it.
        static PREPARING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        home.needs(NEEDED);
        let store = Self(home);
        if !store.is_ready().await? {
            let _one = PREPARING.lock().await;
            if !store.is_ready().await? {
                store.0.update(sqlx::migrate!(), DONE).await?;
            }
        }
        Ok(store)
    }

    async fn is_ready(&self) -> Result<bool> {
        let mut connection = self.connection().await?;
        let there: bool =
            sqlx::query_scalar("select to_regclass($1) is not null").bind(DONE).fetch_one(&mut *connection).await?;
        if !there {
            return Ok(false);
        }
        let newest = format!("select max(version) from {DONE} where success");
        let done: Option<i64> = sqlx::query_scalar(AssertSqlSafe(newest)).fetch_one(&mut *connection).await?;
        Ok(done >= MIGRATIONS.iter().map(|migration| migration.version).max())
    }

    async fn connection(&self) -> Result<HomeConnection> {
        Ok(self.0.connection().await?)
    }

    pub async fn add(&self, title: &str, files: &[Uuid], place: Option<&Thing>) -> Result<Uuid> {
        let id = Uuid::now_v7();
        let mut connection = self.connection().await?;
        let mut tx = connection.begin().await?;
        sqlx::query("insert into entities (id, kind, name) values ($1, 'paper', $2)")
            .bind(id)
            .bind(title)
            .execute(&mut *tx)
            .await?;
        sqlx::query("insert into papers (id, files, place) values ($1, $2, $3)")
            .bind(id)
            .bind(files)
            .bind(place.map(Json))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(id)
    }

    /// The paper that consists of these files, if somebody handed them in before.
    pub async fn made_of(&self, files: &[Uuid]) -> Result<Option<Uuid>> {
        let query = sqlx::query_scalar("select id from papers where files = $1 order by added_at desc limit 1");
        Ok(query.bind(files).fetch_optional(&mut *self.connection().await?).await?)
    }

    /// The newest one that somebody finds there.
    pub async fn at(&self, place: &Thing) -> Result<Option<Uuid>> {
        let query = sqlx::query_scalar("select id from papers where place = $1 order by added_at desc limit 1");
        Ok(query.bind(Json(place)).fetch_optional(&mut *self.connection().await?).await?)
    }

    pub async fn move_to(&self, paper: Uuid, place: &Thing) -> Result<()> {
        let query = sqlx::query("update papers set place = $2 where id = $1").bind(paper).bind(Json(place));
        query.execute(&mut *self.connection().await?).await?;
        Ok(())
    }

    /// The newest first.
    pub async fn papers(&self) -> Result<Vec<PaperRow>> {
        let query = sqlx::query_as(papers!("order by p.added_at desc, p.id desc limit $1")).bind(MOST);
        Ok(query.fetch_all(&mut *self.connection().await?).await?)
    }

    pub async fn paper(&self, id: Uuid) -> Result<Option<PaperRow>> {
        let query = sqlx::query_as(papers!("where p.id = $1")).bind(id);
        Ok(query.fetch_optional(&mut *self.connection().await?).await?)
    }

    pub async fn proposals(&self, papers: &[Uuid]) -> Result<Vec<ProposalRow>> {
        let query = sqlx::query_as("select * from paper_proposals where paper_id = any($1) order by id").bind(papers);
        Ok(query.fetch_all(&mut *self.connection().await?).await?)
    }

    pub async fn proposal(&self, id: Uuid) -> Result<Option<ProposalRow>> {
        let query = sqlx::query_as("select * from paper_proposals where id = $1").bind(id);
        Ok(query.fetch_optional(&mut *self.connection().await?).await?)
    }

    /// Those that nobody has finished reading. What was being added when the hub stopped waits again.
    pub async fn unfinished(&self) -> Result<Vec<Uuid>> {
        let mut connection = self.connection().await?;
        sqlx::query("update paper_proposals set state = 'waiting' where state = 'adding'")
            .execute(&mut *connection)
            .await?;
        let query = sqlx::query_scalar("select id from papers where state = 'reading' order by added_at");
        Ok(query.fetch_all(&mut *connection).await?)
    }

    /// Has it read from the start. What came out of it already stays.
    pub async fn read_again(&self, paper: Uuid) -> Result<bool> {
        let query =
            sqlx::query("update papers set state = 'reading', problem = null where id = $1 and state <> 'reading'");
        Ok(query.bind(paper).execute(&mut *self.connection().await?).await?.rows_affected() == 1)
    }

    pub async fn fail(&self, paper: Uuid, reason: &str) -> Result<()> {
        sqlx::query("update papers set state = 'failed', problem = $2 where id = $1 and state = 'reading'")
            .bind(paper)
            .bind(reason)
            .execute(&mut *self.connection().await?)
            .await?;
        Ok(())
    }

    pub async fn finish(&self, paper: Uuid, read: &Understood) -> Result<()> {
        let mut connection = self.connection().await?;
        let mut tx = connection.begin().await?;
        let done = sqlx::query(
            "update papers set state = 'read', problem = null, sender = $2, summary = $3, content = $4, written = $5
             where id = $1 and state = 'reading'",
        )
        .bind(paper)
        .bind(&read.sender)
        .bind(&read.summary)
        // PostgreSQL has no room for this one character.
        .bind(read.text.replace('\0', ""))
        .bind(read.written.map(|date| date.to_sqlx()))
        .execute(&mut *tx)
        .await?;
        if done.rows_affected() == 0 {
            return Ok(()); // Somebody threw it away in the meantime.
        }
        if !read.title.is_empty() {
            sqlx::query("update entities set name = $2, updated_at = now() where id = $1")
                .bind(paper)
                .bind(&read.title)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("delete from paper_proposals where paper_id = $1 and state in ('waiting', 'dismissed')")
            .bind(paper)
            .execute(&mut *tx)
            .await?;
        for found in &read.found {
            sqlx::query("insert into paper_proposals (id, paper_id, what, quote, doubt) values ($1, $2, $3, $4, $5)")
                .bind(Uuid::now_v7())
                .bind(paper)
                .bind(Json(&found.what))
                .bind(&found.quote)
                .bind(&found.doubt)
                .execute(&mut *tx)
                .await?;
        }
        Ok(tx.commit().await?)
    }

    /// Takes those that still wait, so that pressing twice adds them once. All at the same moment, because everybody who
    /// looks at the paper sees every step.
    pub async fn take(&self, proposals: &[Uuid]) -> Result<Vec<Uuid>> {
        let query = sqlx::query_scalar(
            "update paper_proposals set state = 'adding' where id = any($1) and state = 'waiting' returning id",
        );
        Ok(query.bind(proposals).fetch_all(&mut *self.connection().await?).await?)
    }

    /// Says what became of those that were taken. The others wait again.
    pub async fn settle(&self, taken: &[Uuid], added: &[(Uuid, Suggested, Uuid)]) -> Result<()> {
        let mut connection = self.connection().await?;
        let mut tx = connection.begin().await?;
        for (proposal, what, thing) in added {
            sqlx::query(
                "update paper_proposals set state = 'added', what = $2, thing = $3, doubt = null where id = $1",
            )
            .bind(proposal)
            .bind(Json(what))
            .bind(thing)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query("update paper_proposals set state = 'waiting' where id = any($1) and state = 'adding'")
            .bind(taken)
            .execute(&mut *tx)
            .await?;
        Ok(tx.commit().await?)
    }

    pub async fn set_waiting(&self, proposal: Uuid) -> Result<()> {
        sqlx::query("update paper_proposals set state = 'waiting', thing = null where id = $1")
            .bind(proposal)
            .execute(&mut *self.connection().await?)
            .await?;
        Ok(())
    }

    pub async fn dismiss(&self, proposal: Uuid) -> Result<()> {
        sqlx::query("update paper_proposals set state = 'dismissed' where id = $1 and state = 'waiting'")
            .bind(proposal)
            .execute(&mut *self.connection().await?)
            .await?;
        Ok(())
    }

    pub async fn remove(&self, paper: Uuid) -> Result<()> {
        sqlx::query("delete from papers where id = $1").bind(paper).execute(&mut *self.connection().await?).await?;
        Ok(())
    }
}
