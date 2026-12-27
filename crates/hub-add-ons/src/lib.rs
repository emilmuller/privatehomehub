//! Pages that homes send each other as a copy.
//!
//! What goes along is a [`Package`]: the program, the elements it uses, how its tables look and what it needs, and nothing
//! that anybody has saved with it ([`pack`]). It waits in the home that gets it until somebody there has looked at it.
//!
//! **Nothing in it is believed.** The hub that gets it checks everything, makes the tables itself, and lets the program
//! into the database as a guest, see [`hub_home::Limits`]. So a page from another home gets to what the person has seen in
//! the list and said yes to, whatever its program says or tries.
//!
//! **Libraries** that its programs import from npm go along as names. The hub gets them from npm itself, once somebody tries
//! the page or adds it.
//!
//! **Trying it out** happens in a copy of the database ([`trial`]). Nothing there is real, and one click removes all of it.
//!
//! This keeps its own database, because what is in there was written by others, and the assistant reads all that is in the
//! ones of the home.

mod between;
mod install;
mod needs;
mod noticing;
mod pack;
mod requests;
mod routes;
mod tables;
mod trial;

use std::sync::Arc;

use futures::future::BoxFuture;
use hub_features::{Features, FeaturesError};
use hub_home::{Asking, Home, HomeError, Limits, PrivateHome, PrivateHomes, RestorePoints};
use hub_homes::{Homes, HomesError};
use hub_libraries::{Libraries, LibraryError};
use hub_live::{Live, To};
use hub_protocol::{
    Audience,
    add_ons::{ADD_ONS, AddOns as Overview, Added, Arrived, Need, Package, Review, Updates},
};
use hub_screens::{ScreenError, Screens, Viewer};
use jiff::tz::TimeZone;
use jiff_sqlx::Timestamp as SqlTimestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

pub use between::between_homes;
use install::{Site, There, install};
pub use routes::router;
use trial::Trials;

#[derive(Debug, thiserror::Error)]
pub enum AddOnsError {
    #[error("this add-on does not exist")]
    NotFound,
    /// Shown to people as it is.
    #[error("{0}")]
    Refused(String),
    #[error(transparent)]
    Screen(#[from] ScreenError),
    #[error(transparent)]
    Home(#[from] HomeError),
    #[error(transparent)]
    Homes(#[from] HomesError),
    #[error(transparent)]
    Features(#[from] FeaturesError),
    #[error("a library could not be downloaded: {0}")]
    Library(#[from] LibraryError),
    #[error("the database failed")]
    Database(#[from] sqlx::Error),
}

pub type Result<T, E = AddOnsError> = std::result::Result<T, E>;

/// Whether this account takes care of the hub.
pub type IsOwner = dyn Fn(Uuid) -> BoxFuture<'static, bool> + Send + Sync;

pub struct Setup {
    pub pool: PgPool,
    pub home: Home,
    pub restore_points: RestorePoints,
    pub private: PrivateHomes,
    pub homes: Homes,
    pub screens: Screens,
    pub libraries: Libraries,
    pub features: Features,
    pub live: Live,
    pub is_owner: Box<IsOwner>,
}

/// Cheap to clone.
#[derive(Clone)]
pub struct AddOns(Arc<Inner>);

struct Inner {
    setup: Setup,
    trials: Arc<Trials>,
}

/// What goes from home to home.
#[derive(Debug, Serialize, Deserialize)]
struct Sent {
    #[serde(default)]
    note: String,
    /// Read by whoever adds it, because it can be from a newer hub.
    package: Value,
}

#[derive(FromRow)]
struct Received {
    id: Uuid,
    home: Uuid,
    home_name: String,
    package_id: Uuid,
    package: Value,
    note: String,
    at: SqlTimestamp,
}

#[derive(FromRow)]
struct AddedRow {
    guest: Uuid,
    home: Uuid,
    home_name: String,
    package_id: Uuid,
    owner: Option<Uuid>,
    screen: Uuid,
    version: Uuid,
    at: SqlTimestamp,
}

/// Where somebody wants something: these people, with their database.
struct Target {
    owner: Option<Uuid>,
    place: PrivateHome,
}

/// One that was added and is still there.
struct Here {
    row: AddedRow,
    audience: Audience,
    page: hub_screens::Row,
    limits: Limits,
}

impl AddOns {
    /// Prepares its database.
    pub async fn open(setup: Setup) -> anyhow::Result<Self> {
        hub_migrations::update(sqlx::migrate!(), &setup.pool).await?;
        let trials = Arc::new(Trials::default());
        setup.screens.look_for_trials_in(trials.clone());
        let this = Self(Arc::new(Inner { setup, trials }));
        // Everything else works without them.
        if let Err(error) = this.go_on_with_trials().await {
            tracing::warn!("What people were trying out can't be opened again: {error}");
        }
        Ok(this)
    }

    fn pool(&self) -> &PgPool {
        &self.0.setup.pool
    }

    /// The apps look again.
    fn tell(&self) {
        self.0.setup.live.tell(To::Everyone, ADD_ONS);
    }

    async fn target(&self, me: Asking, audience: Audience) -> Result<Target> {
        let setup = &self.0.setup;
        let owner = setup.private.owner(audience, me.user, me.person)?;
        let place = match owner {
            None => PrivateHome { home: setup.home.clone(), restore_points: setup.restore_points.clone() },
            Some(owner) => setup.private.open(owner).await?,
        };
        Ok(Target { owner, place })
    }

    /// Everybody whose things this person sees, by whose database it is.
    fn audience_of(&self, me: Asking, owner: Option<Uuid>) -> Option<Audience> {
        match owner {
            None => Some(Audience::Home),
            Some(owner) if owner == me.user => Some(Audience::Private),
            Some(circle) => {
                self.0.setup.private.circles().for_person(circle, me.person).map(|_| Audience::Circle(circle))
            }
        }
    }

    async fn viewer(&self, me: Asking) -> Result<Viewer> {
        let home = &self.0.setup.home;
        let name = home.person(me.person).await?.map(|person| person.name).unwrap_or_default();
        let zone = home.time_zone().await?.and_then(|zone| TimeZone::get(&zone).ok());
        Ok(Viewer { id: me.person, name, zone: zone.unwrap_or_else(TimeZone::system) })
    }

    async fn received(&self) -> Result<Vec<Received>> {
        Ok(sqlx::query_as("select * from received order by at desc").fetch_all(self.pool()).await?)
    }

    async fn find(&self, id: Uuid) -> Result<Received> {
        let found = sqlx::query_as("select * from received where id = $1").bind(id).fetch_optional(self.pool());
        found.await?.ok_or(AddOnsError::NotFound)
    }

    /// Those that this person can see and that are still there.
    async fn here(&self, me: Asking) -> Result<Vec<Here>> {
        let rows: Vec<AddedRow> = sqlx::query_as(
            "select guest, home, home_name, package_id, owner, screen, version, at from added order by at desc",
        )
        .fetch_all(self.pool())
        .await?;
        let mut here = Vec::new();
        for row in rows {
            let Some(audience) = self.audience_of(me, row.owner) else { continue };
            let home = self.target(me, audience).await?.place.home;
            let page = hub_screens::list(&home).await?.into_iter().find(|page| page.screen == row.screen);
            let limits = home.guest(row.guest).await?.map(|(_, limits)| limits);
            if let Some((page, limits)) = page.zip(limits) {
                here.push(Here { row, audience, page, limits });
            }
        }
        Ok(here)
    }

    /// All that this person can see.
    pub async fn all(&self, me: Asking) -> Result<Overview> {
        let here = self.here(me).await?;
        let mut arrived = Vec::new();
        for received in self.received().await? {
            arrived.push(self.shown(me, &received, &here).await?);
        }
        let added = here.into_iter().map(|one| Added {
            screen: one.row.screen,
            name: one.page.name,
            icon: one.page.icon,
            from: one.row.home_name,
            audience: one.audience,
            needs: needs::of_limits(&one.limits),
            at: one.row.at.to_jiff(),
        });
        Ok(Overview { arrived, added: added.collect() })
    }

    async fn shown(&self, me: Asking, received: &Received, here: &[Here]) -> Result<Arrived> {
        let text = |part: &str| {
            let text = received.package[part].as_str().unwrap_or_default();
            text.chars().filter(|c| !c.is_control()).take(200).collect::<String>()
        };
        let package = install::read(&received.package);
        let problem = package.as_ref().err().cloned();
        let (name, icon, about, needs) = match package {
            Ok(Package { name, icon, about, needs, .. }) => (name, icon, about, needs),
            Err(_) => (text("name"), "puzzle".into(), text("about"), vec![]),
        };
        let updates = here.iter().find(|one| received.is_newer(&one.row)).map(|one| {
            let known = needs::of_limits(&one.limits);
            let covers = |need: &Need| known.iter().any(|one| one.area == need.area && (one.changes || !need.changes));
            Updates {
                screen: one.row.screen,
                audience: one.audience,
                new_needs: needs.iter().filter(|need| !covers(need)).copied().collect(),
                is_changed_here: one.page.id != one.row.version,
            }
        });
        Ok(Arrived {
            id: received.id,
            name,
            icon,
            about,
            from: received.home_name.clone(),
            note: received.note.clone(),
            at: received.at.to_jiff(),
            needs,
            problem,
            trial: self.trial_of(me, received.id).await?,
            updates,
        })
    }

    /// One that has arrived, with everything that somebody may want to know before they add it.
    pub async fn review(&self, me: Asking, id: Uuid) -> Result<Review> {
        let received = self.find(id).await?;
        let here = self.here(me).await?;
        let arrived = self.shown(me, &received, &here).await?;
        let package = install::read(&received.package);
        let contents = match &package {
            Ok(package) => pack::contents(package),
            // The code is still there for whoever wants to know what this is.
            Err(_) => pack::unreadable(&arrived, &received.package),
        };
        let mut known_kinds = Vec::new();
        if let Ok(package) = &package {
            let its = here.iter().find(|one| received.is_newer(&one.row));
            let mut all = pack::known_kinds(&self.0.setup.home).await?;
            for (_, own) in self.0.setup.private.reach(me.user, me.person).await? {
                all.extend(pack::known_kinds(&own.home).await?);
            }
            let is_strange =
                |kind: &&String| all.contains(*kind) && its.is_none_or(|one| !one.limits.kinds.contains(*kind));
            known_kinds.extend(package.kinds.iter().filter(is_strange).map(|kind| kind.replace('_', " ")));
        }
        Ok(Review { arrived, contents, known_kinds })
    }

    /// Adds it for these people, or brings the one that they have up to date.
    pub async fn add(&self, me: Asking, id: Uuid, audience: Audience) -> Result<Added> {
        let received = self.find(id).await?;
        let package = install::read(&received.package).map_err(AddOnsError::Refused)?;
        let target = self.target(me, audience).await?;
        let there = self.there(me, &received, audience).await?;
        let (own, family) = (&target.place.home, &self.0.setup.home);
        let site = Site { audience, own, family, libraries: &self.0.setup.libraries };
        let installed = install(&site, &package, &received.home_name, there, &self.viewer(me).await?, me).await?;
        sqlx::query(
            "insert into added (guest, home, home_name, package_id, package, owner, screen, version, by_person)
             values ($1, $2, $3, $4, $5, $6, $7, $8, $9)
             on conflict (guest) do update set package = excluded.package, version = excluded.version, at = now(),
                 home_name = excluded.home_name, by_person = excluded.by_person",
        )
        .bind(installed.there.guest)
        .bind(received.home)
        .bind(&received.home_name)
        .bind(received.package_id)
        .bind(&received.package)
        .bind(target.owner)
        .bind(installed.there.screen)
        .bind(installed.version)
        .bind(me.person)
        .execute(self.pool())
        .await?;
        self.forget(received.id).await?;
        let added = self.here(me).await?.into_iter().find(|one| one.row.guest == installed.there.guest);
        let Here { row, page, limits, .. } = added.ok_or(AddOnsError::NotFound)?;
        Ok(Added {
            screen: row.screen,
            name: page.name,
            icon: page.icon,
            from: row.home_name,
            audience,
            needs: needs::of_limits(&limits),
            at: row.at.to_jiff(),
        })
    }

    /// The version that these people have.
    async fn there(&self, me: Asking, received: &Received, audience: Audience) -> Result<Option<There>> {
        let mut here = self.here(me).await?.into_iter();
        let known = here.find(|one| one.audience == audience && received.is_newer(&one.row));
        Ok(known.map(|one| There { guest: one.row.guest, screen: one.row.screen }))
    }

    /// Nobody here wants it. The other home does not hear of that.
    pub async fn decline(&self, id: Uuid) -> Result<()> {
        self.find(id).await?;
        self.forget(id).await
    }

    async fn forget(&self, received: Uuid) -> Result<()> {
        self.end_trials_of(received).await?;
        sqlx::query("delete from received where id = $1").bind(received).execute(self.pool()).await?;
        self.tell();
        Ok(())
    }

    /// Ends the trials that somebody has forgotten, for as long as the hub runs.
    pub async fn work(self) {
        self.keep_trials().await;
    }
}

impl Received {
    /// Whether it is another version of that one.
    fn is_newer(&self, added: &AddedRow) -> bool {
        (self.home, self.package_id) == (added.home, added.package_id)
    }
}
