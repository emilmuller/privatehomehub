use std::{path::Path, sync::Arc};

use anyhow::Context;
use hub_home::{Circles, Furnish, Home, PrivateHomes, RestorePoints};
use hub_live::{Live, To};
use hub_postgres::{AccountDatabases, Database, Engine, Snapshots, close_shared_databases};
use hub_protocol::Audience;
use hub_vault::Vault;
use sqlx::{
    PgPool,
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
    /// For `hub-files`, which prepares it itself.
    pub files: PgPool,
    /// For `hub-messages`, the same.
    pub messages: PgPool,
    /// For `hub-sources`, the same.
    pub sources: PgPool,
    /// For `hub-homes`, the same.
    pub homes: PgPool,
    /// For `hub-posts`, the same.
    pub posts: PgPool,
    /// For `hub-plugins`, the same.
    pub plugins: PgPool,
    /// For `hub-wiki`, the same.
    pub wiki: PgPool,
    /// For `hub-contacts`, the same.
    pub contacts: PgPool,
    /// For `hub-add-ons`, the same.
    pub add_ons: PgPool,
    /// For `hub-libraries`, the same.
    pub libraries: PgPool,
}

/// What every private database starts with. A feature that keeps private things adds itself here, and to
/// [`Databases::prepare`] when it also keeps things for the family.
fn features(family: &Home) -> Vec<Furnish> {
    let family = family.clone();
    vec![
        // Somebody may have another name by now.
        Arc::new(move |home, _| {
            let family = family.clone();
            Box::pin(async move { Ok(home.rename_people(&family.people().await?).await?) })
        }),
        Arc::new(|home, audience| Box::pin(async move { Ok(hub_calendar::furnish(home, audience).await?) })),
        Arc::new(|home, _| Box::pin(async { Ok(hub_contacts::furnish(home).await?) })),
        Arc::new(|home, _| Box::pin(async move { Ok(hub_facts::furnish(&home).await?) })),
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
            Ok((
                vault,
                home,
                restore_points,
                circles,
                [files, messages, sources, homes, posts, plugins, wiki, contacts, add_ons, libraries],
            )) => {
                let secrets = secrets.clone();
                let accounts = AccountDatabases::new(admin, move |role| {
                    secrets.database_password(role).map_err(|error| sqlx::Error::Configuration(error.into()))
                });
                home.open_door(&accounts);
                let private_homes = PrivateHomes::new(&accounts, features(&home), live.clone(), circles);
                Ok(Self {
                    engine,
                    vault,
                    home,
                    restore_points,
                    accounts,
                    private_homes,
                    files,
                    messages,
                    sources,
                    homes,
                    posts,
                    plugins,
                    wiki,
                    contacts,
                    add_ons,
                    libraries,
                })
            }
            Err(error) => {
                if let Some(engine) = engine {
                    engine.stop().await?;
                }
                Err(error)
            }
        }
    }

    async fn prepare(
        admin: &PgConnectOptions,
        secrets: &Secrets,
        live: &Live,
    ) -> anyhow::Result<(Vault, Home, RestorePoints, Circles, [PgPool; 10])> {
        let password = secrets.database_password("vault")?;
        let vault = Database { name: "vault", role: "hub_vault", password: &password, max_connections: 20 };
        let password = secrets.database_password("home")?;
        let home = Database { name: "home", role: "hub_ai", password: &password, max_connections: 20 };
        let password = secrets.database_password("files")?;
        let files = Database { name: "files", role: "hub_files", password: &password, max_connections: 20 };
        let password = secrets.database_password("messages")?;
        let messages = Database { name: "messages", role: "hub_messages", password: &password, max_connections: 20 };
        let password = secrets.database_password("sources")?;
        let sources = Database { name: "sources", role: "hub_sources", password: &password, max_connections: 5 };
        let password = secrets.database_password("homes")?;
        let homes = Database { name: "homes", role: "hub_homes", password: &password, max_connections: 5 };
        let password = secrets.database_password("posts")?;
        let posts = Database { name: "posts", role: "hub_posts", password: &password, max_connections: 10 };
        let password = secrets.database_password("plugins")?;
        let plugins = Database { name: "plugins", role: "hub_plugins", password: &password, max_connections: 5 };
        let password = secrets.database_password("wiki")?;
        let wiki = Database { name: "wiki", role: "hub_wiki", password: &password, max_connections: 20 };
        let password = secrets.database_password("contacts")?;
        let contacts = Database { name: "contacts", role: "hub_contacts", password: &password, max_connections: 10 };
        let password = secrets.database_password("add_ons")?;
        let add_ons = Database { name: "add_ons", role: "hub_add_ons", password: &password, max_connections: 8 };
        let password = secrets.database_password("libraries")?;
        let libraries = Database { name: "libraries", role: "hub_libraries", password: &password, max_connections: 5 };
        let password = secrets.database_password("circles")?;
        let circles = Database { name: "circles", role: "hub_circles", password: &password, max_connections: 5 };

        // Not the settings for the pools below: this role is only for creating databases and copying them.
        let administrator = PgPoolOptions::new()
            .max_connections(1)
            .connect_with(admin.clone())
            .await
            .context("the database cannot be reached")?;
        close_shared_databases(&administrator).await?;
        vault.ensure(&administrator).await?;
        home.ensure(&administrator).await?;
        files.ensure(&administrator).await?;
        messages.ensure(&administrator).await?;
        sources.ensure(&administrator).await?;
        homes.ensure(&administrator).await?;
        posts.ensure(&administrator).await?;
        plugins.ensure(&administrator).await?;
        wiki.ensure(&administrator).await?;
        contacts.ensure(&administrator).await?;
        add_ons.ensure(&administrator).await?;
        libraries.ensure(&administrator).await?;
        circles.ensure(&administrator).await?;
        administrator.close().await;

        let restore_points = RestorePoints::new(admin.clone(), &home, live, To::Everyone);
        restore_points.clean_up().await?;
        let vault = Vault::open(vault.pool(admin), &default_hub_name(), live.clone()).await?;
        let home = Home::open(home.pool(admin), &restore_points, live, To::Everyone).await?;
        home.ensure_assistant().await?;
        hub_calendar::furnish(home.clone(), Audience::Home).await?;
        hub_contacts::furnish(home.clone()).await?;
        hub_facts::furnish(&home).await?;
        hub_features::furnish(&home).await?;
        hub_to_dos::furnish(home.clone()).await?;
        hub_screens::furnish(&home).await?;
        hub_day::furnish(home.clone(), Audience::Home).await?;
        hub_projects::furnish(home.clone()).await?;
        let circles = Circles::open(circles.pool(admin), live.clone()).await?;
        let pools = [files, messages, sources, homes, posts, plugins, wiki, contacts, add_ons, libraries]
            .map(|database| database.pool(admin));
        Ok((vault, home, restore_points, circles, pools))
    }

    /// `None` if they are in a PostgreSQL that is not the hub's own.
    pub fn snapshots(&self) -> Option<Snapshots> {
        self.engine.as_ref().map(Engine::snapshots)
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
