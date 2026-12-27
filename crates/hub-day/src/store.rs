//! What is remembered between two looks: what plans are like, and the words that were made for a day.

use std::collections::HashMap;

use hub_home::{Home, HomeConnection, Tables};
use hub_protocol::{Audience, day::Piece};
use jiff::civil::Date;
use jiff_sqlx::ToSqlx;
use sqlx::types::Json;
use uuid::Uuid;

use crate::{Result, nature::Nature};

static NATURES: Tables = Tables::new(
    || sqlx::migrate!("migrations/natures"),
    "_nature_migrations",
    &[
        ("plan_natures", "words", "text"),
        ("plan_natures", "event", "uuid"),
        ("plan_natures", "outside", "boolean"),
        ("plan_natures", "visit", "boolean"),
        ("plan_natures", "away", "boolean"),
        ("plan_natures", "no_ride", "boolean"),
        ("plan_natures", "unwell", "boolean"),
    ],
);
static WORDS: Tables = Tables::new(
    || sqlx::migrate!("migrations/words"),
    "_day_word_migrations",
    &[
        ("day_words", "day", "date"),
        ("day_words", "facts", "text"),
        ("day_words", "pieces", "jsonb"),
        ("day_words", "time_zone", "text"),
        ("day_words", "clock_24", "boolean"),
        ("day_words", "made_at", "timestamp with time zone"),
    ],
);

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
        NATURES.furnish(&home).await?;
        if audience == Audience::Private {
            WORDS.furnish(&home).await?;
        }
        Ok(Self(home))
    }

    async fn connection(&self) -> Result<HomeConnection> {
        Ok(self.0.connection().await?)
    }

    pub async fn natures(&self, words: &[String]) -> Result<HashMap<String, Nature>> {
        if words.is_empty() {
            return Ok(HashMap::new());
        }
        let known = "select words, outside, visit, away, no_ride, unwell from plan_natures where words = any($1)";
        let rows: Vec<(String, bool, bool, bool, bool, bool)> =
            sqlx::query_as(known).bind(words).fetch_all(&mut *self.connection().await?).await?;
        let nature =
            |(words, outside, visit, away, no_ride, unwell)| (words, Nature { outside, visit, away, no_ride, unwell });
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
                "insert into plan_natures (words, event, outside, visit, away, no_ride, unwell)
                 select $1, e.id, $3, $4, $5, $6, $7 from entities e where e.id = $2
                 on conflict (words) do nothing",
            )
            .bind(words)
            .bind(event)
            .bind(nature.outside)
            .bind(nature.visit)
            .bind(nature.away)
            .bind(nature.no_ride)
            .bind(nature.unwell)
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
