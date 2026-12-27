use std::{path::Path, sync::Arc};

use anyhow::Context;
use hub_home::{Circles, Furnish, Home, PrivateHomes, RestorePoints};
use hub_live::{Live, To};
use hub_postgres::{AccountDatabases, Database, Engine, Snapshots, close_shared_databases};
use hub_protocol::Audience;
use hub_vault::Vault;
use sqlx::{
    AssertSqlSafe, PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};

use crate::{config::Config, secrets::Secrets};

/// The hub's databases, ready to use.
pub struct Databases {
    engine: Option<Engine>,
    pub vault: Vault,
    pub home: Home,
    pub restore_points: RestorePoints,
    pub accounts: AccountDatabases,
    pub private_homes: PrivateHomes,
    // Each of these is for the crate with this name, which prepares it itself.
    pub files: PgPool,
    pub messages: PgPool,
    pub sources: PgPool,
    pub homes: PgPool,
    pub posts: PgPool,
    pub plugins: PgPool,
    pub wiki: PgPool,
    pub contacts: PgPool,
    pub attachments: PgPool,
    pub libraries: PgPool,
}

/// What every private database starts with. A feature that keeps private things adds itself here, and to
/// [`furnish_family`] when it also keeps things for the family.
fn features(family: &Home) -> Vec<Furnish> {
    let family = family.clone();
    vec![
        Arc::new(|home, audience| Box::pin(async move { Ok(hub_calendar::furnish(home, audience).await?) })),
        Arc::new(|home, _| Box::pin(async { Ok(hub_contacts::furnish(home).await?) })),
        // Whoever stands in here for somebody may have another name by now, or have moved in.
        Arc::new(move |home, _| {
            let family = family.clone();
            Box::pin(async move { Ok(home.follow(&family.known(None).await?).await?) })
        }),
        Arc::new(|home, _| Box::pin(async move { Ok(hub_tables::take_over_facts(&home).await?) })),
        Arc::new(|home, _| Box::pin(async move { Ok(hub_features::furnish(&home).await?) })),
        // The page To-do shows where a task came from, so this is there before it.
        Arc::new(|home, _| Box::pin(async { Ok(hub_to_dos::furnish(home).await?) })),
        Arc::new(|home, audience| Box::pin(async move { Ok(hub_screens::move_in(&home, audience).await?) })),
        Arc::new(|home, _| Box::pin(async { Ok(hub_papers::furnish(home).await?) })),
        Arc::new(|home, _| Box::pin(async { Ok(hub_notice::furnish(home).await?) })),
        Arc::new(|home, _| Box::pin(async { Ok(hub_front::furnish(home).await?) })),
        Arc::new(|home, audience| Box::pin(hub_day::furnish(home, audience))),
        Arc::new(|home, _| Box::pin(async { Ok(hub_projects::furnish(home).await?) })),
    ]
}

/// The same for the database of the family. The hub does not start without them.
async fn furnish_family(home: Home) -> anyhow::Result<()> {
    home.ensure_assistant().await?;
    hub_calendar::furnish(home.clone(), Audience::Home).await?;
    hub_contacts::furnish(home.clone()).await?;
    hub_tables::take_over_facts(&home).await?;
    hub_features::furnish(&home).await?;
    hub_to_dos::furnish(home.clone()).await?;
    if let Err(error) = hub_screens::move_in(&home, Audience::Home).await {
        tracing::warn!(%error, "the home begins without the screens every home has");
    }
    hub_day::furnish(home.clone(), Audience::Home).await?;
    Ok(hub_projects::furnish(home).await?)
}

/// Opens the databases of the parts, and creates those that are missing.
struct Opener<'a> {
    admin: &'a PgConnectOptions,
    /// Only for creating databases and copying them. The parts connect with other settings.
    administrator: PgPool,
    secrets: &'a Secrets,
}

impl<'a> Opener<'a> {
    async fn new(admin: &'a PgConnectOptions, secrets: &'a Secrets) -> anyhow::Result<Self> {
        let administrator = PgPoolOptions::new()
            .max_connections(1)
            .connect_with(admin.clone())
            .await
            .context("the database cannot be reached")?;
        close_shared_databases(&administrator).await?;
        Ok(Self { admin, administrator, secrets })
    }

    /// The database of one part, for a role that can do nothing outside of it.
    async fn open(&self, name: &str, max_connections: u32) -> anyhow::Result<PgPool> {
        let (role, password) = (format!("hub_{name}"), self.secrets.database_password(name)?);
        let database = Database { name, role: &role, password: &password, max_connections };
        database.ensure(&self.administrator).await?;
        Ok(database.pool(self.admin))
    }

    /// Removes what is left of the pages that other homes could send as a copy before the first public version: their own
    /// database, the copies in which people tried them, and the roles that they had. A role that a restore point still
    /// mentions stays until that is gone, and nobody can sign in with it.
    async fn forget_add_ons(&self) -> anyhow::Result<()> {
        let left = "select quote_ident(datname) from pg_database
            where pg_get_userbyid(datdba) = 'hub_add_ons' or datname ~ '_trying_[0-9a-f]{32}$'";
        let left: Vec<String> = sqlx::query_scalar(left).fetch_all(&self.administrator).await?;
        for database in left {
            let drop = AssertSqlSafe(format!("drop database if exists {database} with (force)"));
            sqlx::raw_sql(drop).execute(&self.administrator).await?;
        }
        let roles = "do $$
            declare role text;
            begin
                for role in select rolname from pg_roles where rolname ~ '^(hub_add_ons|guest_[0-9a-f]{32})$' loop
                    begin
                        execute format('drop role %I', role);
                    exception when dependent_objects_still_exist then
                        execute format('alter role %I nologin', role);
                    end;
                end loop;
            end $$";
        sqlx::raw_sql(roles).execute(&self.administrator).await?;
        Ok(())
    }
}

impl Databases {
    pub async fn open(config: &Config, data: &Path, secrets: &Secrets, live: &Live) -> anyhow::Result<Self> {
        let (engine, admin) = match &config.database_url {
            Some(url) => (None, url.clone()),
            None => {
                let password = secrets.database_password("admin")?;
                let programs = config.postgres_programs.as_deref();
                let engine = Engine::start(&data.join("postgres"), programs, &password).await?;
                let admin = engine.admin().clone();
                (Some(engine), admin)
            }
        };
        match Self::prepare(&admin, secrets, live).await {
            Ok(this) => Ok(Self { engine, ..this }),
            Err(error) => {
                if let Some(engine) = engine {
                    engine.stop().await?;
                }
                Err(error)
            }
        }
    }

    async fn prepare(admin: &PgConnectOptions, secrets: &Secrets, live: &Live) -> anyhow::Result<Self> {
        let opener = Opener::new(admin, secrets).await?;
        let password = secrets.database_password("home")?;
        let home = Database { name: "home", role: "hub_ai", password: &password, max_connections: 20 };
        home.ensure(&opener.administrator).await?;
        let restore_points = RestorePoints::new(admin.clone(), &home, live, To::Everyone)
            .with_update(|home| Box::pin(furnish_family(home)));
        restore_points.clean_up().await?;
        let home = restore_points.open(home.pool(admin)).await?;

        let passwords = secrets.clone();
        let accounts = AccountDatabases::new(admin.clone(), move |role| {
            passwords.database_password(role).map_err(|error| sqlx::Error::Configuration(error.into()))
        });
        let circles = Circles::open(opener.open("circles", 5).await?, live.clone()).await?;
        let this = Self {
            engine: None,
            vault: Vault::open(opener.open("vault", 20).await?, &default_hub_name(), live.clone()).await?,
            private_homes: PrivateHomes::new(&accounts, features(&home), live.clone(), circles),
            home,
            restore_points,
            accounts,
            files: opener.open("files", 20).await?,
            messages: opener.open("messages", 20).await?,
            sources: opener.open("sources", 5).await?,
            homes: opener.open("homes", 5).await?,
            posts: opener.open("posts", 10).await?,
            plugins: opener.open("plugins", 5).await?,
            wiki: opener.open("wiki", 20).await?,
            contacts: opener.open("contacts", 10).await?,
            attachments: opener.open("attachments", 5).await?,
            libraries: opener.open("libraries", 5).await?,
        };
        opener.forget_add_ons().await?;
        opener.administrator.close().await;
        Ok(this)
    }

    /// `None` if they are in a PostgreSQL that is not the hub's own.
    pub fn snapshots(&self) -> Option<Snapshots> {
        self.engine.as_ref().map(Engine::snapshots)
    }

    /// `None` in the same case.
    pub fn engine(&self) -> Option<Engine> {
        self.engine.clone()
    }

    /// Stops PostgreSQL in the end even if it was running already, because the hub before this one ended suddenly.
    pub fn take_charge(&mut self) {
        if let Some(engine) = &mut self.engine {
            engine.take_charge();
        }
    }

    pub async fn close(self) -> anyhow::Result<()> {
        match self.engine {
            Some(engine) => engine.stop().await,
            None => Ok(()),
        }
    }
}

fn default_hub_name() -> String {
    "Home".into()
}
