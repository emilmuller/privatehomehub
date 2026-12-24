//! What somebody did with notices, in their private database.

use hub_home::{Home, HomeConnection, Part};
use hub_protocol::notices::{Notice, NoticeKind, WantNotices};
use sqlx::{AssertSqlSafe, migrate::Migrator};

use crate::{
    Result,
    order::{Habit, Known},
};

const NEEDED: &[Part] = &[
    ("notices", "id", "text"),
    ("notices", "kind", "text"),
    ("notices", "title", "text"),
    ("notices", "waved_off_at", "timestamp with time zone"),
    ("notices", "pressed_at", "timestamp with time zone"),
    ("notice_kinds", "kind", "text"),
    ("notice_kinds", "wanted", "boolean"),
    ("notice_kinds", "example", "text"),
];

static MIGRATIONS: Migrator = sqlx::migrate!();
/// Which of them this database has had.
const DONE: &str = "_notice_migrations";

pub struct Store(Home);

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

    pub async fn known(&self) -> Result<Known> {
        let mut connection = self.connection().await?;
        let waved_off = sqlx::query_scalar("select id from notices where waved_off_at is not null")
            .fetch_all(&mut *connection)
            .await?;
        let unwanted = sqlx::query_scalar("select kind from notice_kinds where not wanted");
        let unwanted = unwanted.fetch_all(&mut *connection).await?;
        // People change, and so does what is on their mind.
        let habits: Vec<(String, i64, i64)> = sqlx::query_as(
            "select kind, count(waved_off_at), count(pressed_at) from notices
             where greatest(waved_off_at, pressed_at) > now() - interval '90 days' group by kind",
        )
        .fetch_all(&mut *connection)
        .await?;
        let habits = habits.into_iter().map(|(kind, waved_off, pressed)| {
            (kind, Habit { waved_off: waved_off.cast_unsigned() as u32, pressed: pressed.cast_unsigned() as u32 })
        });
        Ok(Known {
            waved_off: waved_off.into_iter().collect(),
            unwanted: unwanted.into_iter().collect(),
            habits: habits.collect(),
        })
    }

    pub async fn wave_off(&self, notice: &Notice) -> Result<()> {
        sqlx::query(
            "insert into notices (id, kind, title, waved_off_at) values ($1, $2, $3, now())
             on conflict (id) do update set title = excluded.title, waved_off_at = now()",
        )
        .bind(&notice.id)
        .bind(&notice.kind)
        .bind(&notice.title)
        .execute(&mut *self.connection().await?)
        .await?;
        Ok(())
    }

    pub async fn bring_back(&self, id: &str) -> Result<()> {
        let mut connection = self.connection().await?;
        sqlx::query("update notices set waved_off_at = null where id = $1").bind(id).execute(&mut *connection).await?;
        sqlx::query("delete from notices where id = $1 and pressed_at is null")
            .bind(id)
            .execute(&mut *connection)
            .await?;
        Ok(())
    }

    pub async fn pressed(&self, notice: &Notice) -> Result<()> {
        sqlx::query(
            "insert into notices (id, kind, title, pressed_at) values ($1, $2, $3, now())
             on conflict (id) do update set title = excluded.title, pressed_at = now()",
        )
        .bind(&notice.id)
        .bind(&notice.kind)
        .bind(&notice.title)
        .execute(&mut *self.connection().await?)
        .await?;
        Ok(())
    }

    pub async fn kinds(&self) -> Result<Vec<NoticeKind>> {
        let kinds: Vec<(String, String, bool, i64, i64)> = sqlx::query_as(
            "select kind,
                    coalesce(nullif(k.example, ''), n.example, ''),
                    coalesce(k.wanted, true),
                    coalesce(n.waved_off, 0),
                    coalesce(n.pressed, 0)
             from notice_kinds k
             full join (
                 select kind, count(waved_off_at) as waved_off, count(pressed_at) as pressed,
                        (array_agg(title order by greatest(waved_off_at, pressed_at) desc))[1] as example
                 from notices group by kind
             ) n using (kind)
             order by coalesce(k.wanted, true), kind",
        )
        .fetch_all(&mut *self.connection().await?)
        .await?;
        let kind = |(kind, example, wanted, waved_off, pressed): (String, String, bool, i64, i64)| NoticeKind {
            kind,
            example,
            wanted,
            waved_off: waved_off.cast_unsigned() as u32,
            pressed: pressed.cast_unsigned() as u32,
        };
        Ok(kinds.into_iter().map(kind).collect())
    }

    pub async fn want(&self, want: &WantNotices) -> Result<()> {
        sqlx::query(
            "insert into notice_kinds (kind, wanted, example) values ($1, $2, $3)
             on conflict (kind) do update set wanted = excluded.wanted,
                 example = coalesce(nullif(excluded.example, ''), notice_kinds.example)",
        )
        .bind(&want.kind)
        .bind(want.wanted)
        .bind(want.because.as_deref().unwrap_or_default())
        .execute(&mut *self.connection().await?)
        .await?;
        Ok(())
    }
}
