//! Screens that the AI makes for whatever a home wants to keep track of.
//!
//! A screen is a small program that says what is to be seen and what people can do there. It is kept as a row in the
//! database it is about, so a screen in the home database is there for everybody the moment it is saved, goes back
//! with a restore point, and moves with a backup.
//!
//! **Privacy.** A shared screen only reaches the home database, whoever looks at it. Otherwise somebody's AI could
//! make one that shows it what others keep to themselves. A private screen belongs to one person or to a circle, is kept in
//! their private database and can change only that.

mod arrange;
mod brings;
mod check;
mod for_home;
mod heal;
mod homes;
mod noticing;
mod on_calendar;
mod outline;
mod routes;
mod rules;
mod run;
mod versions;

pub use brings::{Brings, Every, Rules};
pub use check::{is_icon, no_icon};
pub use heal::Watch;
pub use homes::{SeenPage, between_homes, tables_named_in};
pub use outline::outline;
pub use routes::router;
use run::On;
pub use run::{Attempt, Reach, Result as Ran, Task, Viewer, run};
pub use versions::{
    Change, Maker, ONLY_ADMINISTRATORS_REPLACE, Row, Version, code_of, furnish, history, list, remove, save, undo,
};

use std::sync::LazyLock;

use futures::future::try_join_all;
use hub_home::{Home, HomeError, PrivateHomes};
use hub_homes::{Homes, HomesError};
use hub_live::Live;
use hub_plugins::Plugins;
use hub_protocol::{
    Audience, ProblemCode, customize,
    screens::{Dated, Doing, Glances, Look, Screen, Subject, Touch},
};
use hub_web::ApiError;
use jiff::{civil::Date, tz::TimeZone};
use serde_json::{Map, json};
use uuid::Uuid;

/// How the AI learns to build them.
pub static GUIDE: LazyLock<String> = LazyLock::new(|| {
    let spots = customize::SPOTS.iter().map(|spot| format!("- `{}`: {}.", spot.id, spot.about));
    let pages = customize::PAGES.iter().map(|page| format!("{} ({})", page.id, page.name));
    let guide = include_str!("guide.md").replace("{spots}", &spots.collect::<Vec<_>>().join("\n"));
    let guide = guide.replace("{pages}", &pages.collect::<Vec<_>>().join(", "));
    format!("{guide}\n{PARTS}")
});

/// What a program can use. This is all it takes for something small.
pub const PARTS: &str = include_str!("parts.md");

#[derive(Debug, thiserror::Error)]
pub enum ScreenError {
    #[error("This screen doesn't exist")]
    NotFound,
    /// The program does not work. The text says why.
    #[error("{0}")]
    Broken(String),
    /// What somebody did there works, but not what is to be seen after it. So nothing has changed.
    #[error("{0}")]
    Unshown(String),
    /// It ran into the limits. The program may be fine and the computer busy.
    #[error("{0}")]
    Slow(String),
    /// The program did not do it, and says why in words for people.
    #[error("{0}")]
    Refused(String),
    /// Somebody else has to decide that, says this in words for people.
    #[error("{0}")]
    Forbidden(String),
    #[error("{0}")]
    Home(#[from] HomeError),
    #[error("{0}")]
    Database(#[from] sqlx::Error),
    /// Something with another home.
    #[error("{0}")]
    Homes(#[from] HomesError),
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
    about: "Household chores",
    tables: include_str!("chores.sql"),
    code: include_str!("chores.js"),
};

const PACKING: First = First {
    name: "Packing",
    icon: "suitcase",
    about: "Things to pack for each trip",
    tables: include_str!("packing.sql"),
    code: include_str!("packing.js"),
};

/// Why there is a version that came with the hub. Whatever else is written there was done by the family or the AI.
const FROM_THE_HUB: [&str; 3] = [BEGINNING, BETTER, "Included with every home"];
const BEGINNING: &str = "Included from the start";
const BETTER: &str = "Replaced by the version from a hub update";

/// What every home has from the first day, and every person for themselves. It belongs to them and the AI, who may change
/// it or throw it out like any other screen. Then it stays the way they want it. As long as nobody did, it gets better
/// with every version of the hub.
pub async fn move_in(home: &Home, whose: Audience) -> Result<(), ScreenError> {
    furnish(home).await?;
    let all: &[First] = match whose {
        Audience::Home => &[CHORES, PACKING],
        Audience::Private => &[PACKING],
        // Whoever is in it has these already.
        Audience::Circle(_) => &[],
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
        save(home, &Change { screen, name, icon, about, code, why, ..Change::default() }).await?;
    }
    Ok(())
}

/// What the apps use.
#[derive(Clone)]
pub struct Screens {
    family: Home,
    private: PrivateHomes,
    plugins: Plugins,
    homes: Homes,
    live: Live,
}

/// The account and the person who looks.
#[derive(Clone, Copy)]
struct Asking {
    user: Uuid,
    person: Uuid,
}

/// A screen and where it is kept.
struct Kept {
    audience: Audience,
    home: Home,
    row: Row,
}

impl Kept {
    fn reach<'a>(&'a self, screens: &'a Screens) -> Reach<'a> {
        screens.reach_of(self.audience, &self.home)
    }
}

impl Screens {
    pub fn new(family: Home, private: PrivateHomes, plugins: Plugins, homes: Homes, live: Live) -> Self {
        Self { family, private, plugins, homes, live }
    }

    /// Every database with screens that somebody may see: that of the family, their own and those of their circles.
    async fn databases(&self, asking: Asking) -> Result<Vec<(Audience, Home)>, ScreenError> {
        let own = self.private.reach(asking.user, asking.person).await?.into_iter();
        let family = (Audience::Home, self.family.clone());
        Ok(std::iter::once(family).chain(own.map(|(audience, own)| (audience, own.home))).collect())
    }

    /// Everything that somebody may see, by where it is kept.
    async fn all(&self, asking: Asking) -> Result<Vec<Kept>, ScreenError> {
        let databases = self.databases(asking).await?;
        let lists = try_join_all(databases.iter().map(|(_, home)| list(home))).await?;
        let all = databases.into_iter().zip(lists).flat_map(|((audience, home), rows)| {
            rows.into_iter().map(move |row| Kept { audience, home: home.clone(), row })
        });
        Ok(all.collect())
    }

    async fn list(&self, asking: Asking) -> Result<Vec<Screen>, ScreenError> {
        let kept = self.all(asking).await?.into_iter().map(|kept| kept.row.shown(kept.audience));
        let (private, mut all): (Vec<Screen>, Vec<Screen>) =
            kept.partition(|screen| screen.audience == Audience::Private);
        for own in private {
            // Two that stand in for different pages, or are none, are not the two halves of one place.
            let is_other_half = |screen: &&mut Screen| {
                let is_shared = screen.audience == Audience::Home;
                let has_room = is_shared && screen.mine.is_none() && screen.page && own.page;
                has_room && screen.replaces == own.replaces && is_same(&screen.name, &own.name)
            };
            match all.iter_mut().find(is_other_half) {
                Some(screen) => {
                    screen.mine = Some(own.id);
                    screen.adds.extend(own.adds);
                }
                None => all.push(own),
            }
        }
        all.extend(self.shared_with_us().await?);
        Ok(all)
    }

    async fn touch(&self, asking: Asking, id: Uuid, touch: Touch) -> Result<Look, ScreenError> {
        let viewer = self.viewer(asking, touch.time_zone.as_deref()).await?;
        let kept = match self.find(asking, id).await {
            Err(ScreenError::NotFound) => return self.visit(asking, id, touch).await,
            found => found?,
        };
        let (reach, row) = (kept.reach(self), &kept.row);
        let Touch { state, act, on, .. } = touch;
        let on = match on {
            Some(subject) if row.brings().adds.contains(&subject.spot) => match thing(reach, subject).await? {
                Some(on) => Some(on),
                None => return Ok(Look::default()),
            },
            // It added something there until just now, or it cannot know the thing.
            Some(_) => return Ok(Look::default()),
            None => None,
        };
        let mut ran = match (act, on) {
            (None, None) => heal::show(reach, row, &viewer, &state, || Task::Look).await?,
            (None, Some(on)) => heal::show(reach, row, &viewer, &state, || Task::Add(on.clone(), None)).await?,
            (Some(doing), None) => heal::show(reach, row, &viewer, &state, || Task::Act(doing.clone())).await?,
            (Some(doing), Some(on)) => {
                heal::show(reach, row, &viewer, &state, || Task::Add(on.clone(), Some(doing.clone()))).await?
            }
        };
        ran.looks.pop().ok_or(ScreenError::NotFound)
    }

    /// The screens that put something into the calendar, for somebody with this account.
    pub async fn with_calendar(&self, user: Uuid, person: Uuid) -> Result<Vec<Screen>, ScreenError> {
        let all = self.all(Asking { user, person }).await?.into_iter();
        let dated = all.filter(|kept| kept.row.brings().calendar);
        Ok(dated.map(|kept| kept.row.shown(kept.audience)).collect())
    }

    /// What a screen puts into the calendar from the first to the last day, both included, for whoever looks.
    pub async fn calendar(
        &self,
        (user, person): (Uuid, Uuid),
        screen: Uuid,
        (from, to): (Date, Date),
        zone: Option<&str>,
    ) -> Result<Vec<Dated>, ScreenError> {
        let asking = Asking { user, person };
        let kept = self.find(asking, screen).await?;
        let viewer = self.viewer(asking, zone).await?;
        Ok(heal::show(kept.reach(self), &kept.row, &viewer, &Map::new(), || Task::Calendar(from, to)).await?.dated)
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

    /// What there is to say on Home. Anybody in the room can read it there, so the private screens say nothing. Neither
    /// does one that fails.
    async fn glances(&self, asking: Asking, zone: Option<&str>) -> Result<Glances, ScreenError> {
        let viewer = self.viewer(asking, zone).await?;
        let reach = self.reach_of(Audience::Home, &self.family);
        let mut glances = Glances::new();
        for row in list(&self.family).await?.into_iter().filter(|row| row.brings().glance) {
            match heal::show(reach, &row, &viewer, &Map::new(), || Task::Glance).await {
                Ok(Ran { glance: Some(glance), .. }) => drop(glances.insert(row.screen, glance)),
                Ok(_) => {}
                Err(error) => tracing::debug!("The screen {} has no glance: {error}", row.name),
            }
        }
        Ok(glances)
    }

    async fn remove(&self, asking: Asking, id: Uuid) -> Result<(), ScreenError> {
        let kept = self.find(asking, id).await?;
        let by = Maker { person: Some(asking.person), assistant: false };
        remove(&kept.home, id, "Deleted in the app", by).await.map(drop)
    }

    async fn find(&self, asking: Asking, id: Uuid) -> Result<Kept, ScreenError> {
        for (audience, home) in self.databases(asking).await? {
            if let Some(row) = list(&home).await?.into_iter().find(|row| row.screen == id) {
                return Ok(Kept { audience, home, row });
            }
        }
        Err(ScreenError::NotFound)
    }

    /// What a screen gets to that is kept there. Whoever sees a private one also sees what belongs to the family.
    fn reach_of<'a>(&'a self, audience: Audience, own: &'a Home) -> Reach<'a> {
        let family = (audience != Audience::Home).then_some(&self.family);
        Reach { own, family, house: Some(&self.plugins) }
    }

    async fn viewer(&self, asking: Asking, zone: Option<&str>) -> Result<Viewer, ScreenError> {
        let name = self.family.person(asking.person).await?.map(|person| person.name).unwrap_or_default();
        let zone = zone.and_then(|zone| TimeZone::get(zone).ok()).unwrap_or(TimeZone::UTC);
        Ok(Viewer { id: asking.person, name, zone })
    }
}

/// Looks up what a program is asked to add something to. The app only says which one it is, and here is decided whether
/// the program may know of it: one for everyone never hears of what somebody keeps to themselves. Then it is nothing.
async fn thing(reach: Reach<'_>, Subject { spot, id, day }: Subject) -> Result<Option<On>, ScreenError> {
    let Some(kind) = customize::spot(&spot).map(|spot| spot.kind) else {
        return Ok(Some(On { spot, thing: json!({ "day": day }) }));
    };
    let own = if reach.family.is_some() { "private" } else { "home" };
    for (home, place) in std::iter::once((reach.own, own)).chain(reach.family.map(|family| (family, "home"))) {
        let query = sqlx::query_scalar("select name from entities where id = $1 and kind = $2").bind(id).bind(kind);
        let name: Option<String> = query.fetch_optional(&mut *home.connection().await?).await?;
        if let Some(name) = name {
            let thing = json!({ "id": id, "kind": kind, "name": name, "day": day, "place": place });
            return Ok(Some(On { spot, thing }));
        }
    }
    Ok(None)
}

impl From<ScreenError> for ApiError {
    fn from(error: ScreenError) -> Self {
        match error {
            ScreenError::NotFound => Self::not_found(),
            ScreenError::Broken(problem) | ScreenError::Unshown(problem) | ScreenError::Slow(problem) => {
                Self::bad_request(problem)
            }
            ScreenError::Refused(words) => Self::refused(words),
            ScreenError::Forbidden(words) => Self::new(ProblemCode::NotAllowed, words),
            ScreenError::Home(error) => Self::internal(error),
            ScreenError::Database(error) => Self::internal(error),
            ScreenError::Homes(error) => error.into(),
        }
    }
}
