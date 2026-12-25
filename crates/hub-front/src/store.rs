//! What is remembered about somebody's Home, in their private database.

use std::collections::HashMap;

use hub_home::{Home, HomeConnection, Part as Column};
use hub_notice::Asked;
use hub_protocol::front::{HomeSize, HomeThing, HomeWish, Wish};
use jiff::{Timestamp, ToSpan, civil::Date};
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use sqlx::{AssertSqlSafe, migrate::Migrator, types::Json};

use crate::{
    Result,
    choose::{Last, Pick},
    offer::{Offer, Worth, key, kind_name},
    part::Part,
};

const NEEDED: &[Column] = &[
    ("home_pages", "situation", "text"),
    ("home_pages", "things", "jsonb"),
    ("home_pages", "worth", "jsonb"),
    ("home_pages", "day", "date"),
    ("home_pages", "shown_at", "timestamp with time zone"),
    ("home_wishes", "kind", "text"),
    ("home_wishes", "id", "text"),
    ("home_wishes", "show", "boolean"),
    ("home_wishes", "size", "text"),
    ("home_wishes", "place", "integer"),
    ("home_looks", "only_one", "boolean"),
    ("home_looks", "looked_at", "timestamp with time zone"),
    ("home_looks", "time_zone", "text"),
    ("home_looks", "clock_24", "boolean"),
    ("home_looks", "kept", "jsonb"),
    ("home_opened", "kind", "text"),
    ("home_opened", "id", "text"),
    ("home_opened", "part", "text"),
    ("home_opened", "day", "date"),
    ("home_opened", "times", "integer"),
];

static MIGRATIONS: Migrator = sqlx::migrate!();
/// Which of them this database has had.
const DONE: &str = "_home_page_migrations";

/// A choice is made again after this, because people change.
const OLD: i64 = 21;
/// So many days count for what somebody often opens.
const LATELY: i64 = 30;
/// On this many days they have to have opened something.
const OFTEN: i64 = 3;
/// So much of it is told.
const MOST_HABITS: i64 = 4;

pub struct Store(Home);

/// A choice that was made before.
pub struct Page {
    pub picks: Vec<Pick>,
    pub day: Date,
}

/// Where and when somebody looked at their Home the last time.
pub struct Look {
    pub at: Timestamp,
    pub time_zone: String,
    pub clock_24: bool,
    /// What stays there when it is not to change.
    pub kept: Option<Vec<Pick>>,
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
                let tables =
                    [("home_pages", ["*"]), ("home_wishes", ["*"]), ("home_looks", ["*"]), ("home_opened", ["*"])];
                let tables: Vec<(&str, &[&str])> = tables.iter().map(|(table, all)| (*table, all.as_slice())).collect();
                store.0.leave_out_of_search(&tables).await?;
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

    /// What was chosen for a situation, unless that is long ago.
    pub async fn page(&self, situation: &str, today: Date) -> Result<Option<Page>> {
        let row: Option<(Json<Vec<Pick>>, jiff_sqlx::Date)> =
            sqlx::query_as("select things, day from home_pages where situation = $1 and day > $2")
                .bind(situation)
                .bind(today.saturating_sub(OLD.days()).to_sqlx())
                .fetch_optional(&mut *self.connection().await?)
                .await?;
        Ok(row.map(|(picks, day)| Page { picks: picks.0, day: day.to_jiff() }))
    }

    /// What was on Home last, whatever the situation was.
    pub async fn last(&self, asked: &Asked) -> Result<Last> {
        type Row = (String, Json<Vec<Pick>>, Json<HashMap<String, Worth>>, SqlTimestamp);
        let row: Option<Row> =
            sqlx::query_as("select situation, things, worth, shown_at from home_pages order by shown_at desc limit 1")
                .fetch_optional(&mut *self.connection().await?)
                .await?;
        let moment = |at: Timestamp| {
            let at = asked.zone.to_datetime(at);
            (at.date(), Part::of(at.time()))
        };
        let last = |(situation, picks, worth, shown_at): Row| Last {
            situation,
            picks: picks.0,
            worth: worth.0,
            is_now: moment(shown_at.to_jiff()) == moment(asked.now),
        };
        Ok(row.map(last).unwrap_or_default())
    }

    /// The choice for this situation is on Home again.
    pub async fn shown(&self, situation: &str, asked: &Asked) -> Result<()> {
        sqlx::query("update home_pages set shown_at = $2 where situation = $1")
            .bind(situation)
            .bind(asked.now.to_sqlx())
            .execute(&mut *self.connection().await?)
            .await?;
        Ok(())
    }

    /// How often something was chosen on a day.
    pub async fn times(&self, day: Date) -> Result<i64> {
        let times = sqlx::query_scalar("select count(*) from home_pages where day = $1").bind(day.to_sqlx());
        Ok(times.fetch_one(&mut *self.connection().await?).await?)
    }

    pub async fn keep_page(&self, situation: &str, picks: &[Pick], offers: &[Offer], asked: &Asked) -> Result<()> {
        let day = asked.today();
        let worth: HashMap<String, Worth> = offers.iter().map(|offer| (offer.key(), offer.worth)).collect();
        let mut connection = self.connection().await?;
        sqlx::query("delete from home_pages where day <= $1")
            .bind(day.saturating_sub(OLD.days()).to_sqlx())
            .execute(&mut *connection)
            .await?;
        sqlx::query(
            "insert into home_pages (situation, things, worth, day, shown_at) values ($1, $2, $3, $4, $5)
             on conflict (situation) do update set things = excluded.things, worth = excluded.worth, day = excluded.day,
                 shown_at = excluded.shown_at",
        )
        .bind(situation)
        .bind(Json(picks))
        .bind(Json(worth))
        .bind(day.to_sqlx())
        .bind(asked.now.to_sqlx())
        .execute(&mut *connection)
        .await?;
        Ok(())
    }

    /// By the name of the thing.
    pub async fn wishes(&self) -> Result<HashMap<String, Wish>> {
        type Row = (String, String, Option<bool>, Option<String>, Option<i32>);
        let rows: Vec<Row> = sqlx::query_as("select kind, id, show, size, place from home_wishes")
            .fetch_all(&mut *self.connection().await?)
            .await?;
        let wish = |(kind, id, show, size, place): Row| {
            let size = size.and_then(|size| HomeSize::ALL.into_iter().find(|known| crate::ask::name(*known) == size));
            let name = if id.is_empty() { kind } else { format!("{kind}:{id}") };
            (name, Wish { show, size, place: place.and_then(|place| u32::try_from(place).ok()) })
        };
        Ok(rows.into_iter().map(wish).collect())
    }

    /// Takes over what somebody wants, and says what they wanted before.
    pub async fn want(&self, new: &HomeWish) -> Result<Wish> {
        let before = self.wishes().await?.remove(&key(&new.thing)).unwrap_or_default();
        let mut connection = self.connection().await?;
        let (kind, id) = (kind_name(new.thing.kind), &new.thing.id);
        if new.wish.is_empty() {
            sqlx::query("delete from home_wishes where kind = $1 and id = $2")
                .bind(kind)
                .bind(id)
                .execute(&mut *connection)
                .await?;
            return Ok(before);
        }
        sqlx::query(
            "insert into home_wishes (kind, id, show, size, place) values ($1, $2, $3, $4, $5)
             on conflict (kind, id) do update
             set show = excluded.show, size = excluded.size, place = excluded.place",
        )
        .bind(kind)
        .bind(id)
        .bind(new.wish.show)
        .bind(new.wish.size.map(crate::ask::name))
        .bind(new.wish.place.map(|place| i32::try_from(place).unwrap_or(i32::MAX)))
        .execute(&mut *connection)
        .await?;
        Ok(before)
    }

    pub async fn look(&self) -> Result<Option<Look>> {
        let row: Option<(SqlTimestamp, String, bool, Option<Json<Vec<Pick>>>)> =
            sqlx::query_as("select looked_at, time_zone, clock_24, kept from home_looks limit 1")
                .fetch_optional(&mut *self.connection().await?)
                .await?;
        Ok(row.map(|(at, time_zone, clock_24, kept)| Look {
            at: at.to_jiff(),
            time_zone,
            clock_24,
            kept: kept.map(|kept| kept.0),
        }))
    }

    pub async fn looked(&self, asked: &Asked) -> Result<()> {
        sqlx::query(
            "insert into home_looks (looked_at, time_zone, clock_24) values ($1, $2, $3)
             on conflict (only_one) do update set looked_at = excluded.looked_at, time_zone = excluded.time_zone,
                 clock_24 = excluded.clock_24",
        )
        .bind(asked.now.to_sqlx())
        .bind(asked.zone.iana_name().unwrap_or("UTC"))
        .bind(asked.clock_24)
        .execute(&mut *self.connection().await?)
        .await?;
        Ok(())
    }

    /// Says what stays on Home from now on. With nothing, it is chosen for them again.
    pub async fn keep(&self, kept: Option<&[Pick]>) -> Result<()> {
        sqlx::query(
            "insert into home_looks (kept) values ($1) on conflict (only_one) do update set kept = excluded.kept",
        )
        .bind(kept.map(Json))
        .execute(&mut *self.connection().await?)
        .await?;
        Ok(())
    }

    pub async fn opened(&self, thing: &HomeThing, part: Part, today: Date) -> Result<()> {
        let mut connection = self.connection().await?;
        sqlx::query("delete from home_opened where day <= $1")
            .bind(today.saturating_sub(LATELY.days()).to_sqlx())
            .execute(&mut *connection)
            .await?;
        sqlx::query(
            "insert into home_opened (kind, id, part, day) values ($1, $2, $3, $4)
             on conflict (kind, id, part, day) do update set times = home_opened.times + 1",
        )
        .bind(kind_name(thing.kind))
        .bind(&thing.id)
        .bind(part.words())
        .bind(today.to_sqlx())
        .execute(&mut *connection)
        .await?;
        Ok(())
    }

    /// The names of what they often open at this time of the day.
    pub async fn habits(&self, part: Part) -> Result<Vec<String>> {
        let rows: Vec<(String, String)> = sqlx::query_as(
            "select kind, id from home_opened where part = $1 group by kind, id having count(*) >= $2
             order by count(*) desc, kind, id limit $3",
        )
        .bind(part.words())
        .bind(OFTEN)
        .bind(MOST_HABITS)
        .fetch_all(&mut *self.connection().await?)
        .await?;
        let name = |(kind, id): (String, String)| if id.is_empty() { kind } else { format!("{kind}:{id}") };
        Ok(rows.into_iter().map(name).collect())
    }
}
