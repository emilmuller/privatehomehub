//! What is remembered between two looks: what plans are like, and the words that were made for a day.

use std::collections::HashMap;

use hub_home::{Home, HomeConnection, Part};
use hub_protocol::{Audience, day::Piece};
use jiff::civil::Date;
use jiff_sqlx::ToSqlx;
use sqlx::{AssertSqlSafe, migrate::Migrator, types::Json};
use uuid::Uuid;

use crate::{Result, nature::Nature};

const NATURES: &[Part] = &[
    ("plan_natures", "words", "text"),
    ("plan_natures", "event", "uuid"),
    ("plan_natures", "outside", "boolean"),
    ("plan_natures", "visit", "boolean"),
    ("plan_natures", "away", "boolean"),
    ("plan_natures", "no_ride", "boolean"),
];
const WORDS: &[Part] = &[
    ("day_words", "day", "date"),
    ("day_words", "facts", "text"),
    ("day_words", "pieces", "jsonb"),
    ("day_words", "time_zone", "text"),
    ("day_words", "clock_24", "boolean"),
    ("day_words", "made_at", "timestamp with time zone"),
];

static FOR_NATURES: Migrator = sqlx::migrate!("migrations/natures");
static FOR_WORDS: Migrator = sqlx::migrate!("migrations/words");
/// Which of them a database has had.
const NATURES_DONE: &str = "_nature_migrations";
const WORDS_DONE: &str = "_day_word_migrations";

/// In the database of whoever can see the plans. Only the one of a person has words for days.
pub struct Store(Home);

/// Where somebody looked at their day the last time.
pub struct LastLook {
    pub time_zone: String,
    pub clock_24: bool,
}

impl Store {
    /// Gets the database ready. Cheap after the first time, so it is done for every request: going back to an old
    /// restore point can take the tables away while the hub runs.
    pub async fn open(home: Home, audience: Audience) -> Result<Self> {
        /// Only one at a time, so that nobody sees half of it.
        static PREPARING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let store = Self(home);
        store.0.needs(NATURES);
        let is_private = audience == Audience::Private;
        if is_private {
            store.0.needs(WORDS);
        }
        let is_ready = async || {
            anyhow::Ok(
                store.has_all(&FOR_NATURES, NATURES_DONE).await?
                    && (!is_private || store.has_all(&FOR_WORDS, WORDS_DONE).await?),
            )
        };
        if !is_ready().await? {
            let _one = PREPARING.lock().await;
            if !is_ready().await? {
                store.0.update(sqlx::migrate!("migrations/natures"), NATURES_DONE).await?;
                if is_private {
                    store.0.update(sqlx::migrate!("migrations/words"), WORDS_DONE).await?;
                }
            }
        }
        Ok(store)
    }

    async fn has_all(&self, migrations: &Migrator, done: &str) -> Result<bool> {
        let mut connection = self.connection().await?;
        let there: bool =
            sqlx::query_scalar("select to_regclass($1) is not null").bind(done).fetch_one(&mut *connection).await?;
        if !there {
            return Ok(false);
        }
        let newest = format!("select max(version) from {done} where success");
        let newest: Option<i64> = sqlx::query_scalar(AssertSqlSafe(newest)).fetch_one(&mut *connection).await?;
        Ok(newest >= migrations.iter().map(|migration| migration.version).max())
    }

    async fn connection(&self) -> Result<HomeConnection> {
        Ok(self.0.connection().await?)
    }

    pub async fn natures(&self, words: &[String]) -> Result<HashMap<String, Nature>> {
        if words.is_empty() {
            return Ok(HashMap::new());
        }
        let rows: Vec<(String, bool, bool, bool, bool)> =
            sqlx::query_as("select words, outside, visit, away, no_ride from plan_natures where words = any($1)")
                .bind(words)
                .fetch_all(&mut *self.connection().await?)
                .await?;
        let nature = |(words, outside, visit, away, no_ride)| (words, Nature { outside, visit, away, no_ride });
        Ok(rows.into_iter().map(nature).collect())
    }

    /// Each with its words and one of the events that have them, which it is forgotten with.
    pub async fn learn(&self, natures: impl IntoIterator<Item = (String, Uuid, Nature)>) -> Result<()> {
        let mut connection = self.connection().await?;
        for (words, event, nature) in natures {
            // It was called something else before.
            sqlx::query("delete from plan_natures where event = $1 and words <> $2")
                .bind(event)
                .bind(&words)
                .execute(&mut *connection)
                .await?;
            sqlx::query(
                "insert into plan_natures (words, event, outside, visit, away, no_ride)
                 select $1, e.id, $3, $4, $5, $6 from entities e where e.id = $2
                 on conflict (words) do nothing",
            )
            .bind(words)
            .bind(event)
            .bind(nature.outside)
            .bind(nature.visit)
            .bind(nature.away)
            .bind(nature.no_ride)
            .execute(&mut *connection)
            .await?;
        }
        Ok(())
    }

    pub async fn words(&self, day: Date, facts: &str) -> Result<Option<Vec<Piece>>> {
        let words: Option<Json<Vec<Piece>>> =
            sqlx::query_scalar("select pieces from day_words where day = $1 and facts = $2 and pieces <> '[]'")
                .bind(day.to_sqlx())
                .bind(facts)
                .fetch_optional(&mut *self.connection().await?)
                .await?;
        Ok(words.map(|words| words.0))
    }

    /// How often words were made for a day.
    pub async fn times(&self, day: Date) -> Result<i64> {
        let times = sqlx::query_scalar("select count(*) from day_words where day = $1").bind(day.to_sqlx());
        Ok(times.fetch_one(&mut *self.connection().await?).await?)
    }

    pub async fn keep_words(&self, day: Date, facts: &str, pieces: &[Piece], look: &LastLook) -> Result<()> {
        let mut connection = self.connection().await?;
        sqlx::query("delete from day_words where day < $1 - 3").bind(day.to_sqlx()).execute(&mut *connection).await?;
        // Only how often it was matters from now on. What they said may be about something that is private again.
        sqlx::query("update day_words set pieces = '[]' where day = $1 and facts <> $2")
            .bind(day.to_sqlx())
            .bind(facts)
            .execute(&mut *connection)
            .await?;
        sqlx::query(
            "insert into day_words (day, facts, pieces, time_zone, clock_24) values ($1, $2, $3, $4, $5)
             on conflict (day, facts) do update set pieces = excluded.pieces, made_at = now()",
        )
        .bind(day.to_sqlx())
        .bind(facts)
        .bind(Json(pieces))
        .bind(&look.time_zone)
        .bind(look.clock_24)
        .execute(&mut *connection)
        .await?;
        Ok(())
    }

    /// Where the last words were for, if somebody still reads them. They are thrown away after some days.
    pub async fn last_look(&self) -> Result<Option<LastLook>> {
        let row: Option<(String, bool)> =
            sqlx::query_as("select time_zone, clock_24 from day_words order by made_at desc limit 1")
                .fetch_optional(&mut *self.connection().await?)
                .await?;
        Ok(row.map(|(time_zone, clock_24)| LastLook { time_zone, clock_24 }))
    }
}
