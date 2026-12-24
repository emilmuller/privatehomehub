//! The themes made at home are in the database of the home, and what somebody chose is in their own.

use hub_home::{Home, HomeConnection, Part};
use hub_themes::{Choice, Theme};
use sqlx::{AssertSqlSafe, migrate::Migrator, types::Json};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::{LookError, Result, Who};

/// Creates or updates the tables if they need it. Cheap after the first time, so it is done for every request: going back
/// to an old restore point can take them away while the hub runs.
async fn ready(home: &Home, needed: &'static [Part], migrations: Migrator, list: &'static str) -> Result<()> {
    /// Only one at a time, so that nobody sees half of it.
    static PREPARING: Mutex<()> = Mutex::const_new(());
    home.needs(needed);
    let newest = migrations.iter().map(|migration| migration.version).max();
    if !is_ready(home, newest, list).await? {
        let _one = PREPARING.lock().await;
        if !is_ready(home, newest, list).await? {
            home.update(migrations, list).await?;
        }
    }
    Ok(())
}

async fn is_ready(home: &Home, newest: Option<i64>, list: &str) -> Result<bool> {
    let mut connection = home.connection().await?;
    let there: bool =
        sqlx::query_scalar("select to_regclass($1) is not null").bind(list).fetch_one(&mut *connection).await?;
    if !there {
        return Ok(false);
    }
    let done = format!("select max(version) from {list} where success");
    let done: Option<i64> = sqlx::query_scalar(AssertSqlSafe(done)).fetch_one(&mut *connection).await?;
    Ok(done >= newest)
}

/// The themes that were made at home.
pub struct Made(Home);

impl Made {
    pub async fn open(home: Home) -> Result<Self> {
        const NEEDED: &[Part] = &[("themes", "id", "uuid"), ("themes", "theme", "jsonb"), ("themes", "made_by", "uuid")];
        ready(&home, NEEDED, sqlx::migrate!("migrations/home"), "_theme_migrations").await?;
        Ok(Self(home))
    }

    async fn connection(&self) -> Result<HomeConnection> {
        Ok(self.0.connection().await?)
    }

    pub async fn all(&self) -> Result<Vec<Theme>> {
        let rows: Vec<(Uuid, serde_json::Value)> =
            sqlx::query_as("select id, theme from themes order by created_at, id")
                .fetch_all(&mut *self.connection().await?)
                .await?;
        let read = |(id, theme): (Uuid, _)| {
            // The AI can write to the table as well, and one bad theme must not cost anybody the others.
            let theme = serde_json::from_value::<Theme>(theme).map_err(|error| error.to_string());
            theme
                .and_then(|theme| theme.tidied().map_err(|error| error.to_string()))
                .inspect_err(|error| tracing::warn!("The theme {id} cannot be read: {error}"))
                .ok()
                .map(|theme| Theme { id: id.to_string(), ..theme })
        };
        Ok(rows.into_iter().filter_map(read).collect())
    }

    pub async fn add(&self, person: Uuid, theme: Theme) -> Result<Theme> {
        let id = Uuid::now_v7();
        let theme = Theme { id: id.to_string(), ..theme };
        sqlx::query("insert into themes (id, theme, made_by) values ($1, $2, $3)")
            .bind(id)
            .bind(Json(&theme))
            .bind(person)
            .execute(&mut *self.connection().await?)
            .await?;
        Ok(theme)
    }

    /// Whether somebody may change it.
    pub async fn check(&self, who: Who, id: Uuid) -> Result<()> {
        let made_by: Option<Option<Uuid>> = sqlx::query_scalar("select made_by from themes where id = $1")
            .bind(id)
            .fetch_optional(&mut *self.connection().await?)
            .await?;
        match made_by {
            None => Err(LookError::NotFound),
            Some(maker) if who.is_owner || maker == Some(who.person) => Ok(()),
            Some(_) => Err(LookError::NotYours),
        }
    }

    pub async fn change(&self, id: Uuid, theme: Theme) -> Result<Theme> {
        let theme = Theme { id: id.to_string(), ..theme };
        sqlx::query("update themes set theme = $2 where id = $1")
            .bind(id)
            .bind(Json(&theme))
            .execute(&mut *self.connection().await?)
            .await?;
        Ok(theme)
    }

    pub async fn delete(&self, id: Uuid) -> Result<()> {
        sqlx::query("delete from themes where id = $1").bind(id).execute(&mut *self.connection().await?).await?;
        Ok(())
    }
}

/// What one person chose.
pub struct Chosen(Home);

impl Chosen {
    pub async fn open(home: Home) -> Result<Self> {
        const NEEDED: &[Part] = &[
            ("theme_choice", "theme", "text"),
            ("theme_choice", "seasons", "boolean"),
            ("theme_choice", "holidays", "boolean"),
            ("theme_choice", "without", "ARRAY"),
        ];
        ready(&home, NEEDED, sqlx::migrate!("migrations/own"), "_theme_choice_migrations").await?;
        Ok(Self(home))
    }

    pub async fn choice(&self) -> Result<Choice> {
        let row: Option<(String, bool, bool, Vec<String>)> =
            sqlx::query_as("select theme, seasons, holidays, without from theme_choice")
                .fetch_optional(&mut *self.0.connection().await?)
                .await?;
        let choice = |(theme, seasons, holidays, without)| Choice { theme, seasons, holidays, without };
        Ok(row.map(choice).unwrap_or_default())
    }

    pub async fn choose(&self, choice: &Choice) -> Result<()> {
        sqlx::query(
            "insert into theme_choice (theme, seasons, holidays, without) values ($1, $2, $3, $4)
             on conflict (only_one) do update set theme = excluded.theme, seasons = excluded.seasons,
                 holidays = excluded.holidays, without = excluded.without",
        )
        .bind(&choice.theme)
        .bind(choice.seasons)
        .bind(choice.holidays)
        .bind(&choice.without)
        .execute(&mut *self.0.connection().await?)
        .await?;
        Ok(())
    }
}
