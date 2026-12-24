//! Screens that the AI makes for whatever a home wants to keep track of.
//!
//! A screen is a small program that says what is to be seen and what people can do there. It is kept as a row in the
//! database it is about, so a screen in the home database is there for everybody the moment it is saved, goes back
//! with a restore point, and moves with a backup.
//!
//! **Privacy.** A shared screen only reaches the home database, whoever looks at it. Otherwise somebody's AI could
//! make one that shows it what others keep to themselves. A private screen belongs to one person, is kept in their
//! private database and can change only that.

mod check;
mod noticing;
mod on_calendar;
mod outline;
mod routes;
mod run;

pub use check::{is_icon, no_icon};
pub use outline::outline;
pub use routes::router;
pub use run::{Attempt, Reach, Result as Ran, Task, Viewer, run};

use hub_home::{Home, HomeError, PrivateHomes};
use hub_plugins::Plugins;
use hub_protocol::{
    calendar::Audience,
    screens::{Dated, Doing, Glances, Look, Screen, Touch},
};
use hub_web::ApiError;
use jiff::{civil::Date, tz::TimeZone};
use serde_json::Map;
use uuid::Uuid;

/// How the AI learns to build them.
pub const GUIDE: &str = concat!(include_str!("guide.md"), "\n", include_str!("parts.md"));

/// What a program can use. This is all it takes for something small.
pub const PARTS: &str = include_str!("parts.md");

#[derive(Debug, thiserror::Error)]
pub enum ScreenError {
    #[error("There is no such screen")]
    NotFound,
    /// The program does not work. The text says why.
    #[error("{0}")]
    Broken(String),
    /// The program did not do it, and says why in words for people.
    #[error("{0}")]
    Refused(String),
    #[error("{0}")]
    Home(#[from] HomeError),
    #[error("{0}")]
    Database(#[from] sqlx::Error),
}

/// The newest version of a screen.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Row {
    pub screen: Uuid,
    pub name: String,
    pub icon: String,
    pub about: String,
    pub code: String,
}

impl Row {
    fn shown(self, private: bool) -> Screen {
        Screen { id: self.screen, name: self.name, icon: self.icon, about: self.about, private, mine: None }
    }
}

/// Whether people take these for the same name.
fn is_same(one: &str, other: &str) -> bool {
    one.trim().to_lowercase() == other.trim().to_lowercase()
}

/// Whether it defines a function with this name, such as the one that fills the calendar.
fn defines(code: &str, name: &str) -> bool {
    [format!("function {name}("), format!("const {name} "), format!("{name} =")]
        .iter()
        .any(|start| code.contains(start))
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Version {
    pub id: Uuid,
    pub why: String,
    pub created_at: jiff_sqlx::Timestamp,
}

/// What a screen becomes.
pub struct Change<'a> {
    pub screen: Uuid,
    pub name: &'a str,
    pub icon: &'a str,
    pub about: &'a str,
    pub code: &'a str,
    /// What is new, in one sentence.
    pub why: &'a str,
}

/// Puts the table for screens into a database.
pub async fn furnish(home: &Home) -> Result<(), HomeError> {
    // The AI can delete it like any other table. This brings it back, and does nothing when all is well.
    let mut connection = home.connection().await?;
    sqlx::raw_sql(include_str!("screens.sql")).execute(&mut *connection).await?;
    home.announce_new_tables(&mut connection).await?;
    drop(connection);
    // The apps list them all, and what is shown on them has tables of its own.
    home.leave_out_of_search(&[("screens", &["*"])]).await
}

/// A screen that is there from the first day.
struct First {
    name: &'static str,
    icon: &'static str,
    about: &'static str,
    tables: &'static str,
    code: &'static str,
}

const CHORES: First = First {
    name: "Chores",
    icon: "chores",
    about: "What has to be done at home",
    tables: include_str!("chores.sql"),
    code: include_str!("chores.js"),
};

const PACKING: First = First {
    name: "Packing",
    icon: "suitcase",
    about: "What to take along on each trip",
    tables: include_str!("packing.sql"),
    code: include_str!("packing.js"),
};

/// Why there is a version that came with the hub. Whatever else is written there was done by the family or the AI.
const FROM_THE_HUB: [&str; 3] = [BEGINNING, BETTER, "Every home begins with it"];
const BEGINNING: &str = "It is there from the beginning";
const BETTER: &str = "A newer hub came with a better one";

/// What every home has from the first day, and every person for themselves. It belongs to them and the AI, who may change
/// it or throw it out like any other screen. Then it stays the way they want it. As long as nobody did, it gets better
/// with every version of the hub.
pub async fn move_in(home: &Home, whose: Audience) -> Result<(), ScreenError> {
    furnish(home).await?;
    let all: &[First] = match whose {
        Audience::Family => &[CHORES, PACKING],
        Audience::OnlyMe => &[PACKING],
    };
    for first in all {
        let mut connection = home.connection().await?;
        let query = "select exists (select 1 from screens where name = $1)";
        let is_known: bool = sqlx::query_scalar(query).bind(first.name).fetch_one(&mut *connection).await?;
        let (screen, why) = if is_known {
            let query = "select screen from (
                    select distinct on (screen) * from screens where screen is not null order by screen, id desc
                ) newest where name = $1 and not removed and why = any($2) and (icon, about, code) <> ($3, $4, $5)";
            let query = sqlx::query_scalar(query).bind(first.name).bind(&FROM_THE_HUB[..]);
            let query = query.bind(first.icon).bind(first.about).bind(first.code);
            let Some(older) = query.fetch_optional(&mut *connection).await? else { continue };
            (older, BETTER)
        } else {
            (Uuid::now_v7(), BEGINNING)
        };
        sqlx::raw_sql(first.tables).execute(&mut *connection).await?;
        home.announce_new_tables(&mut connection).await?;
        drop(connection);
        let First { name, icon, about, code, .. } = *first;
        save(home, &Change { screen, name, icon, about, code, why }).await?;
    }
    Ok(())
}

/// The screens in one database, the oldest first, so that they keep their places.
pub async fn list(home: &Home) -> Result<Vec<Row>, ScreenError> {
    let query = "select screen, name, icon, about, code from (
            select distinct on (screen) *, min(created_at) over (partition by screen) as first from screens
            where screen is not null order by screen, id desc
        ) newest where not removed order by first, screen";
    match sqlx::query_as(query).fetch_all(&mut *home.connection().await?).await {
        // The AI can delete the table like any other. Then there are no screens until somebody makes one.
        Err(sqlx::Error::Database(error)) if matches!(error.code().as_deref(), Some("42P01" | "42703")) => Ok(vec![]),
        other => Ok(other?),
    }
}

pub async fn save(home: &Home, change: &Change<'_>) -> Result<(), ScreenError> {
    let insert = "insert into screens (screen, name, icon, about, code, why) values ($1, $2, $3, $4, $5, $6)";
    let run = async || -> Result<(), ScreenError> {
        let query = sqlx::query(insert).bind(change.screen).bind(change.name).bind(change.icon);
        let query = query.bind(change.about).bind(change.code).bind(change.why);
        query.execute(&mut *home.connection().await?).await?;
        Ok(())
    };
    if let Err(first) = run().await {
        tracing::debug!("Saving a screen failed, so its table is made again: {first}");
        furnish(home).await?;
        return run().await;
    }
    Ok(())
}

pub async fn remove(home: &Home, screen: Uuid, why: &str) -> Result<(), ScreenError> {
    let query = "insert into screens (screen, name, icon, about, code, why, removed)
        select screen, name, icon, about, code, $2, true from screens where screen = $1 order by id desc limit 1";
    let done = sqlx::query(query).bind(screen).bind(why).execute(&mut *home.connection().await?).await?;
    if done.rows_affected() == 0 { Err(ScreenError::NotFound) } else { Ok(()) }
}

/// The newest versions of a screen, the newest first.
pub async fn history(home: &Home, screen: Uuid) -> Result<Vec<Version>, ScreenError> {
    let query = "select id, why, created_at from screens where screen = $1 order by id desc limit 20";
    Ok(sqlx::query_as(query).bind(screen).fetch_all(&mut *home.connection().await?).await?)
}

/// The program of an earlier version.
pub async fn code_of(home: &Home, screen: Uuid, version: Uuid) -> Result<Option<String>, ScreenError> {
    let query = sqlx::query_scalar("select code from screens where screen = $1 and id = $2");
    Ok(query.bind(screen).bind(version).fetch_optional(&mut *home.connection().await?).await?)
}

/// What the apps use.
#[derive(Clone)]
pub struct Screens {
    family: Home,
    private: PrivateHomes,
    plugins: Plugins,
}

/// The account and the person who looks.
#[derive(Clone, Copy)]
struct Asking {
    user: Uuid,
    person: Uuid,
}

impl Screens {
    pub fn new(family: Home, private: PrivateHomes, plugins: Plugins) -> Self {
        Self { family, private, plugins }
    }

    async fn list(&self, asking: Asking) -> Result<Vec<Screen>, ScreenError> {
        let own = self.private.open(asking.user).await?.home;
        let (shared, private) = tokio::try_join!(list(&self.family), list(&own))?;
        let mut all: Vec<Screen> = shared.into_iter().map(|row| row.shown(false)).collect();
        for row in private {
            match all.iter_mut().find(|screen| !screen.private && is_same(&screen.name, &row.name)) {
                Some(screen) if screen.mine.is_none() => screen.mine = Some(row.screen),
                _ => all.push(row.shown(true)),
            }
        }
        Ok(all)
    }

    async fn touch(&self, asking: Asking, id: Uuid, touch: Touch) -> Result<Look, ScreenError> {
        let own = self.private.open(asking.user).await?.home;
        let viewer = self.viewer(asking, touch.time_zone.as_deref()).await?;
        let task = touch.act.map_or(Task::Look, Task::Act);
        let (reach, row) = self.find(&own, id).await?;
        let mut ran = run(reach, &row.code, &viewer, touch.state, task).await?;
        ran.looks.pop().ok_or(ScreenError::NotFound)
    }

    /// The screens that put something into the calendar, for somebody with this account.
    pub async fn with_calendar(&self, user: Uuid) -> Result<Vec<Screen>, ScreenError> {
        let own = self.private.open(user).await?.home;
        let (shared, private) = tokio::try_join!(list(&self.family), list(&own))?;
        let all = shared.into_iter().map(|row| (row, false)).chain(private.into_iter().map(|row| (row, true)));
        let dated = all.filter(|(row, _)| defines(&row.code, "calendar"));
        Ok(dated.map(|(row, private)| row.shown(private)).collect())
    }

    /// What a screen puts into the calendar from the first to the last day, both included, for whoever looks.
    pub async fn calendar(
        &self,
        (user, person): (Uuid, Uuid),
        screen: Uuid,
        (from, to): (Date, Date),
        zone: Option<&str>,
    ) -> Result<Vec<Dated>, ScreenError> {
        let own = self.private.open(user).await?.home;
        let (reach, row) = self.find(&own, screen).await?;
        let viewer = self.viewer(Asking { user, person }, zone).await?;
        Ok(run(reach, &row.code, &viewer, Map::new(), Task::Calendar(from, to)).await?.dated)
    }

    /// Runs an action of a screen from outside of it, such as a tick in the calendar.
    pub async fn act(
        &self,
        (user, person): (Uuid, Uuid),
        screen: Uuid,
        doing: Doing,
        zone: Option<&str>,
    ) -> Result<Look, ScreenError> {
        let touch = Touch { act: Some(doing), time_zone: zone.map(str::to_owned), ..Touch::default() };
        self.touch(Asking { user, person }, screen, touch).await
    }

    /// What there is to say on Home. A screen that fails has nothing to say there.
    async fn glances(&self, asking: Asking, zone: Option<&str>) -> Result<Glances, ScreenError> {
        let own = self.private.open(asking.user).await?.home;
        let viewer = self.viewer(asking, zone).await?;
        let mut glances = Glances::new();
        for (reach, rows) in [
            (Reach { own: &self.family, family: None, house: Some(&self.plugins) }, list(&self.family).await?),
            (Reach { own: &own, family: Some(&self.family), house: Some(&self.plugins) }, list(&own).await?),
        ] {
            for row in rows.into_iter().filter(|row| row.code.contains("glance")) {
                match run(reach, &row.code, &viewer, Map::new(), Task::Glance).await {
                    Ok(Ran { glance: Some(glance), .. }) => drop(glances.insert(row.screen, glance)),
                    Ok(_) => {}
                    Err(error) => tracing::debug!("The screen {} has no glance: {error}", row.name),
                }
            }
        }
        // The two halves of one place have one line together, and what is for everybody comes first.
        for Screen { id, mine, .. } in self.list(asking).await? {
            if let Some(glance) = mine.and_then(|mine| glances.remove(&mine)) {
                glances.entry(id).or_insert(glance);
            }
        }
        Ok(glances)
    }

    async fn remove(&self, asking: Asking, id: Uuid) -> Result<(), ScreenError> {
        let own = self.private.open(asking.user).await?.home;
        let (reach, _) = self.find(&own, id).await?;
        remove(reach.own, id, "Removed in the app").await
    }

    async fn find<'a>(&'a self, own: &'a Home, id: Uuid) -> Result<(Reach<'a>, Row), ScreenError> {
        if let Some(row) = list(&self.family).await?.into_iter().find(|row| row.screen == id) {
            return Ok((Reach { own: &self.family, family: None, house: Some(&self.plugins) }, row));
        }
        let row = list(own).await?.into_iter().find(|row| row.screen == id).ok_or(ScreenError::NotFound)?;
        Ok((Reach { own, family: Some(&self.family), house: Some(&self.plugins) }, row))
    }

    async fn viewer(&self, asking: Asking, zone: Option<&str>) -> Result<Viewer, ScreenError> {
        let name = self.family.person(asking.person).await?.map(|person| person.name).unwrap_or_default();
        let zone = zone.and_then(|zone| TimeZone::get(zone).ok()).unwrap_or(TimeZone::UTC);
        Ok(Viewer { id: asking.person, name, zone })
    }
}

impl From<ScreenError> for ApiError {
    fn from(error: ScreenError) -> Self {
        match error {
            ScreenError::NotFound => Self::not_found(),
            ScreenError::Broken(problem) => Self::bad_request(problem),
            ScreenError::Refused(words) => Self::refused(words),
            ScreenError::Home(error) => Self::internal(error),
            ScreenError::Database(error) => Self::internal(error),
        }
    }
}
