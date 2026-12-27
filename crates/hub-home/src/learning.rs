//! What the changes in a database say about how people want things: what they changed of what the assistant had done, and
//! what they add again and again. It is counted here, so nobody has to believe what a model thinks it noticed.

use jiff::{Timestamp, civil::Date, tz::TimeZone};
use jiff_sqlx::{Date as SqlDate, Timestamp as SqlTimestamp, ToSqlx};
use sqlx::FromRow;
use uuid::Uuid;

use crate::{Home, Result, changes::without_stamps, undo::Change};

/// Whoever changes something later than this changes it because it is different now, and not because it was wrong.
const STILL_MEANS_IT: &str = "7 days";

/// How far back something can have come up.
const LOOKS_BACK: &str = "90 days";

/// Something can happen twice by accident. On so many days, it is a habit.
const OFTEN: i64 = 3;

/// Somebody changed or deleted what the assistant had written.
#[derive(Debug, Clone)]
pub struct Corrected {
    pub at: Timestamp,
    pub person: Option<Uuid>,
    pub change: Change,
}

/// Somebody adds the same thing again and again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repeated {
    pub table: String,
    /// What it is called each time.
    pub name: String,
    pub person: Option<Uuid>,
    /// The latest one.
    pub thing: Option<Uuid>,
    /// The days on which it happened, the earliest first.
    pub days: Vec<Date>,
}

impl Home {
    /// What people changed since then of what the assistant had done shortly before, the latest first. Without what they
    /// undid, see [`Self::deeds`]. Only what this person did if there is one.
    pub async fn corrected(&self, since: Timestamp, person: Option<Uuid>, most: usize) -> Result<Vec<Corrected>> {
        #[derive(FromRow)]
        struct Row {
            at: SqlTimestamp,
            person: Option<Uuid>,
            #[sqlx(flatten)]
            change: Change,
        }
        let query = format!(
            "select c.at, c.person, c.tab, c.was::text, c.became::text from hub.changes c
             where c.at > $1 and c.deed is not null and not c.by_assistant and c.undoes is null and c.was ->> 'id' is not null
                 and ($2::uuid is null or c.person = $2)
                 and (select e.by_assistant from hub.changes e
                      where e.id < c.id and e.deed is not null and e.at > c.at - interval '{STILL_MEANS_IT}' and e.tab = c.tab
                          and coalesce(e.became, e.was) ->> 'id' = c.was ->> 'id'
                      order by e.id desc limit 1)
             order by c.id desc limit $3"
        );
        let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(query))
            .bind(since.to_sqlx())
            .bind(person)
            .bind(most as i64)
            .fetch_all(&mut *self.connection().await?)
            .await?;
        let rows = rows.into_iter().map(|Row { at, person, change }| Corrected {
            at: at.to_jiff(),
            person,
            change: without_stamps(change),
        });
        Ok(rows.filter(|row| row.change.was != row.change.became).collect())
    }

    /// What people added under the same name on several days, if it came up again since then, the latest first.
    pub async fn repeated(
        &self,
        since: Timestamp,
        person: Option<Uuid>,
        zone: &TimeZone,
        most: usize,
    ) -> Result<Vec<Repeated>> {
        #[derive(FromRow)]
        struct Row {
            tab: String,
            name: String,
            person: Option<Uuid>,
            thing: Option<String>,
            days: Vec<SqlDate>,
        }
        // What says how a thing is called differs from table to table.
        let query = format!(
            "select tab, (array_agg(name order by id desc))[1] as name, person,
                 (array_agg(thing order by id desc))[1] as thing, array_agg(distinct day order by day) as days
             from (select id, case when tab = 'entities' then became ->> 'kind' else tab end as tab, person, at, (at at time zone $3)::date as day, became ->> 'id' as thing,
                       btrim(coalesce(became ->> 'name', became ->> 'title', became ->> 'text')) as name
                   from hub.changes
                   where deed is not null and was is null and undoes is null and home is null and not by_assistant
                       and at > now() - interval '{LOOKS_BACK}' and ($2::uuid is null or person = $2)) added
             where name <> '' and length(name) <= 200
             group by tab, person, lower(name)
             having count(distinct day) >= {OFTEN} and max(at) > $1
             order by max(at) desc limit $4"
        );
        let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(query))
            .bind(since.to_sqlx())
            .bind(person)
            .bind(zone.iana_name().unwrap_or("UTC"))
            .bind(most as i64)
            .fetch_all(&mut *self.connection().await?)
            .await?;
        let rows = rows.into_iter().map(|row| Repeated {
            table: row.tab,
            name: row.name,
            person: row.person,
            thing: row.thing.and_then(|id| id.parse().ok()),
            days: row.days.into_iter().map(SqlDate::to_jiff).collect(),
        });
        Ok(rows.collect())
    }
}
