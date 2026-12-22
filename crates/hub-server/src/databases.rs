use std::{path::Path, time::Duration};

use anyhow::Context;
use hub_home::{Home, RestorePoints};
use hub_postgres::{Database, Engine};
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
}

impl Databases {
    pub async fn open(config: &Config, data: &Path, secrets: &Secrets) -> anyhow::Result<Self> {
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
        match Self::prepare(&admin, secrets).await {
            Ok((vault, home, restore_points)) => Ok(Self { engine, vault, home, restore_points }),
            Err(error) => {
                if let Some(engine) = engine {
                    engine.stop().await?;
                }
                Err(error)
            }
        }
    }

    async fn prepare(admin: &PgConnectOptions, secrets: &Secrets) -> anyhow::Result<(Vault, Home, RestorePoints)> {
        let password = secrets.database_password("vault")?;
        let vault = Database { name: "vault", role: "hub_vault", password: &password, max_connections: 20 };
        let password = secrets.database_password("home")?;
        let home = Database { name: "home", role: "hub_ai", password: &password, max_connections: 20 };

        // Not the settings for the pools below: this role is only for creating databases and copying them.
        let administrator = PgPoolOptions::new()
            .max_connections(1)
            .connect_with(admin.clone())
            .await
            .context("the database cannot be reached")?;
        vault.ensure(&administrator).await?;
        home.ensure(&administrator).await?;
        administrator.close().await;

        let restore_points = RestorePoints::new(admin.clone(), &home);
        restore_points.clean_up().await?;
        let vault = Vault::open(pool(&vault, admin), &default_hub_name()).await?;
        let home = Home::open(pool(&home, admin)).await?;
        Ok((vault, home, restore_points))
    }

    pub async fn close(self) -> anyhow::Result<()> {
        match self.engine {
            Some(engine) => engine.stop().await,
            None => Ok(()),
        }
    }
}

fn pool(database: &Database<'_>, admin: &PgConnectOptions) -> PgPool {
    PgPoolOptions::new()
        .max_connections(database.max_connections - 4) // Leaves room for commands run next to the server.
        .acquire_timeout(Duration::from_secs(15))
        .connect_lazy_with(database.options(admin))
}

fn default_hub_name() -> String {
    "Home".into()
}
