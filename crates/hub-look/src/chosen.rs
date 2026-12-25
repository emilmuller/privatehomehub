use hub_home::{Home, Part};
use hub_themes::Choice;
use jiff::Timestamp;
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::{AssertSqlSafe, migrate::Migrator};
use tokio::sync::Mutex;

use crate::Result;

fn migrations() -> Migrator {
    sqlx::migrate!()
}

/// The feature has a list of its own of what was done, because others keep theirs in the same database.
const DONE: &str = "_theme_choice_migrations";
/// What the queries below use.
const NEEDED: &[Part] = &[
    ("theme_choice", "theme", "text"),
    ("theme_choice", "seasons", "boolean"),
    ("theme_choice", "holidays", "boolean"),
    ("theme_choice", "without", "ARRAY"),
    ("theme_choice", "chosen_at", "timestamp with time zone"),
];

/// What one person chose, in their private database.
pub struct Chosen(Home);

impl Chosen {
    /// Creates or updates the table if it needs it. Cheap after the first time, so it is done for every request: going
    /// back to an old restore point can take it away while the hub runs.
    pub async fn open(home: Home) -> Result<Self> {
        /// Only one at a time, so that nobody sees half of it.
        static PREPARING: Mutex<()> = Mutex::const_new(());
        home.needs(NEEDED);
        let this = Self(home);
        if !this.is_ready().await? {
            let _one = PREPARING.lock().await;
            if !this.is_ready().await? {
                this.0.update(migrations(), DONE).await?;
            }
        }
        Ok(this)
    }

    async fn is_ready(&self) -> Result<bool> {
        let mut connection = self.0.connection().await?;
        let there: bool =
            sqlx::query_scalar("select to_regclass($1) is not null").bind(DONE).fetch_one(&mut *connection).await?;
        if !there {
            return Ok(false);
        }
        let done = format!("select max(version) from {DONE} where success");
        let done: Option<i64> = sqlx::query_scalar(AssertSqlSafe(done)).fetch_one(&mut *connection).await?;
        Ok(done >= migrations().iter().map(|migration| migration.version).max())
    }

    pub async fn choice(&self) -> Result<Choice> {
        let row: Option<(String, bool, bool, Vec<String>)> =
            sqlx::query_as("select theme, seasons, holidays, without from theme_choice")
                .fetch_optional(&mut *self.0.connection().await?)
                .await?;
        let choice = |(theme, seasons, holidays, without)| Choice { theme, seasons, holidays, without };
        Ok(row.map(choice).unwrap_or_default())
    }

    /// When they last chose something that they want to see. None if they never did.
    pub async fn chosen_at(&self) -> Result<Option<Timestamp>> {
        let at: Option<Option<SqlTimestamp>> = sqlx::query_scalar("select chosen_at from theme_choice")
            .fetch_optional(&mut *self.0.connection().await?)
            .await?;
        Ok(at.flatten().map(SqlTimestamp::to_jiff))
    }

    pub async fn choose(&self, choice: &Choice) -> Result<()> {
        let before = self.choice().await?;
        // Whoever turns something off does not ask for another theme. Whoever chooses the same one again asks for that.
        let is_new = *choice == before
            || choice.theme != before.theme
            || (choice.seasons && !before.seasons)
            || (choice.holidays && !before.holidays);
        sqlx::query(
            "insert into theme_choice (theme, seasons, holidays, without, chosen_at)
             values ($1, $2, $3, $4, case when $5 then now() end)
             on conflict (only_one) do update set theme = excluded.theme, seasons = excluded.seasons,
                 holidays = excluded.holidays, without = excluded.without,
                 chosen_at = coalesce(excluded.chosen_at, theme_choice.chosen_at)",
        )
        .bind(&choice.theme)
        .bind(choice.seasons)
        .bind(choice.holidays)
        .bind(&choice.without)
        .bind(is_new)
        .execute(&mut *self.0.connection().await?)
        .await?;
        Ok(())
    }
}
