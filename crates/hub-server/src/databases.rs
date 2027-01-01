#[cfg(test)]
mod tests;

use std::{path::Path, sync::Arc, time::UNIX_EPOCH};

use anyhow::{Context, ensure};
use hub_home::{Circles, Home, PrivateHomes, RestorePoints, rooms::Rooms, shared::EVERYBODY};
use hub_live::Live;
use hub_postgres::{AccountDatabases, Database, Engine, Snapshots, close_shared_databases};
use hub_protocol::Audience;
use hub_vault::Vault;
use jiff::Timestamp;
use sqlx::{
    AssertSqlSafe, PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use uuid::Uuid;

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

/// What the features keep in the hub's database, once for everybody. The hub does not start without it.
async fn furnish(home: Home) -> anyhow::Result<()> {
    hub_calendar::furnish(&home).await?;
    hub_contacts::furnish(&home).await?;
    hub_screens::furnish(&home).await?;
    hub_to_dos::furnish(&home).await?;
    hub_papers::furnish(&home).await?;
    hub_projects::furnish(&home).await?;
    hub_features::furnish(&home).await?;
    hub_notice::furnish(&home).await?;
    hub_front::furnish(&home).await?;
    hub_day::furnish(&home).await?;
    hub_plugins::furnish(&home).await?;
    hub_rules::furnish(&home).await?;
    hub_files::furnish(&home).await?;
    Ok(hub_posts::furnish(&home).await?)
}

/// Another one after every update.
fn this_program() -> String {
    let made = std::env::current_exe().and_then(std::fs::metadata).and_then(|file| Ok((file.len(), file.modified()?)));
    match made {
        Ok((len, at)) => format!("{len} {}", at.duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos()),
        Err(_) => Uuid::now_v7().to_string(),
    }
}

/// What the family begins with, and each person and each group with something of their own.
async fn move_in(home: Home, audience: Audience) -> anyhow::Result<()> {
    hub_calendar::move_in(&home, audience).await?;
    Ok(hub_screens::move_in(&home, audience).await?)
}

/// Whoever has an account is somebody at home, also if what the family sees is from before they were added.
pub async fn know_everybody(vault: &Vault, home: &Home) -> anyhow::Result<()> {
    for (person, account) in vault.accounts().await? {
        home.ensure_person(person, &account.username).await?;
        home.set_at_home(person, true).await?;
    }
    Ok(())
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

    /// Brings over what is there from before the first public version, when everyone at home, each account, each group and the
    /// assistant in a chat had a database of their own. This can go once no such hub is left.
    async fn bring_former(
        &self,
        rooms: &Rooms,
        accounts: &AccountDatabases,
        vault: &Vault,
        circles: &Circles,
    ) -> anyhow::Result<()> {
        let is_there = "select exists (select from pg_database where datname = 'home')";
        if !sqlx::query_scalar(is_there).fetch_one(&self.administrator).await? {
            return Ok(());
        }
        let password = self.secrets.database_password("home")?;
        let family = Database { name: "home", role: "hub_ai", password: &password, max_connections: 5 };
        let bring = async |former: PgPool, audience: Uuid, circles: &[Uuid]| {
            let brought =
                rooms.bring_former(&former, audience, circles).await.context("something of before is lost")?;
            former.close().await;
            tracing::info!("Brought {} rows into the one database", brought.new);
            brought.left_out.iter().for_each(|what| tracing::warn!("Left behind in a database of before: {what}"));
            anyhow::Ok(())
        };
        bring(family.pool(self.admin), EVERYBODY, &[]).await?;
        // Groups and accounts that are deleted can still be restored.
        let groups = circles.all().into_iter().map(|circle| circle.id).chain(circles.expired(Timestamp::MAX));
        let mut all: Vec<(Uuid, Vec<Uuid>)> = groups.map(|group| (group, vec![])).collect();
        for (user, person) in vault.owners().await?.into_iter().chain(vault.owners_of_removed().await?) {
            all.push((user, circles.of(person).into_iter().map(|circle| circle.id).collect()));
        }
        // The assistant has things of its own in a chat.
        let messages = self.open("messages", 5).await?;
        if sqlx::query_scalar("select to_regclass('ai_rooms') is not null").fetch_one(&messages).await? {
            let chats: Vec<Uuid> = sqlx::query_scalar("select memory from ai_rooms").fetch_all(&messages).await?;
            all.extend(chats.into_iter().map(|chat| (chat, vec![])));
        }
        messages.close().await;
        let private = accounts.each::<PgPool>("private");
        for (audience, circles) in all {
            let former =
                private.open_if_there(audience, async |database| Ok::<_, sqlx::Error>(database.pool())).await?;
            if let Some(former) = former {
                bring(former, audience, &circles).await?;
            }
        }
        Ok(())
    }

    /// Removes what is left from before the first public version, when each person had a database of their own.
    async fn forget_former(&self) -> anyhow::Result<()> {
        let left = "select quote_ident(datname) from pg_database
            where datname ~ '^(home|private_[0-9a-f]{14})(_restore_[0-9a-f]{32}|_incoming|_trying_[0-9a-f]{32})?$'
                or pg_get_userbyid(datdba) = 'hub_add_ons'";
        let left: Vec<String> = sqlx::query_scalar(left).fetch_all(&self.administrator).await?;
        for database in left {
            let drop = AssertSqlSafe(format!("drop database if exists {database} with (force)"));
            sqlx::raw_sql(drop).execute(&self.administrator).await?;
        }
        let roles = "do $$
            declare role text;
            begin
                for role in select rolname from pg_roles
                    where rolname ~ '^(hub_ai|hub_add_ons|guest_[0-9a-f]{32}|private_[0-9a-f]{14})$'
                loop
                    execute format('drop role %I', role);
                end loop;
            end $$";
        sqlx::raw_sql(roles).execute(&self.administrator).await?;
        Ok(())
    }
}

/// The PostgreSQL that has the databases, and how its administrator connects. It is started if it does not run yet.
async fn server(config: &Config, data: &Path, secrets: &Secrets) -> anyhow::Result<(Option<Engine>, PgConnectOptions)> {
    if let Some(url) = &config.database_url {
        return Ok((None, url.clone()));
    }
    let password = secrets.database_password("admin")?;
    let programs = config.postgres_programs.as_deref();
    let engine = Engine::start(&data.join("postgres"), programs, &password).await?;
    let admin = engine.admin().clone();
    Ok((Some(engine), admin))
}

impl Databases {
    pub async fn open(config: &Config, data: &Path, secrets: &Secrets, live: &Live) -> anyhow::Result<Self> {
        let (engine, admin) = server(config, data, secrets).await?;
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
        let password = |secrets: &Secrets| {
            let secrets = secrets.clone();
            move |role: &str| secrets.database_password(role).map_err(|error| sqlx::Error::Configuration(error.into()))
        };
        let rooms = Rooms::open(admin, password(secrets), live, &this_program(), furnish).await?;
        let vault = Vault::open(opener.open("vault", 20).await?, &default_hub_name(), live.clone()).await?;
        let accounts = AccountDatabases::new(admin.clone(), password(secrets));
        let circles = Circles::open(opener.open("circles", 5).await?, live.clone()).await?;
        opener.bring_former(&rooms, &accounts, &vault, &circles).await?;
        let home = rooms.seen_by(EVERYBODY).await?;
        home.ensure_assistant().await?;
        move_in(home.clone(), Audience::Home).await?;
        know_everybody(&vault, &home).await?;
        let this = Self {
            engine: None,
            vault,
            private_homes: PrivateHomes::new(
                &rooms,
                vec![Arc::new(|home, audience| Box::pin(move_in(home, audience)))],
                live.clone(),
                circles,
            ),
            restore_points: RestorePoints::new(&home, live),
            home,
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
        // Last, so that they are still there if something above fails.
        opener.forget_former().await?;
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

/// What the commands on the hub's own computer need. The hub can be running, and people can be working with it, so these only
/// connect to what it has set up. See [`Home::beside`].
pub struct Beside {
    engine: Option<Engine>,
    pub vault: Vault,
    pub restore_points: RestorePoints,
}

impl Beside {
    pub async fn open(config: &Config, data: &Path, secrets: &Secrets) -> anyhow::Result<Self> {
        let (engine, admin) = server(config, data, secrets).await?;
        match Self::connect(&admin, secrets).await {
            Ok((vault, restore_points)) => Ok(Self { engine, vault, restore_points }),
            Err(error) => {
                if let Some(engine) = engine {
                    engine.stop().await?;
                }
                Err(error)
            }
        }
    }

    async fn connect(admin: &PgConnectOptions, secrets: &Secrets) -> anyhow::Result<(Vault, RestorePoints)> {
        let administrator = PgPoolOptions::new().max_connections(1).connect_with(admin.clone()).await;
        let administrator = administrator.context("the database cannot be reached")?;
        let is_set_up = Home::is_set_up(&administrator).await?;
        administrator.close().await;
        ensure!(is_set_up, "the hub isn't set up yet. Start it once, then try again");

        let live = Live::default();
        let password = secrets.database_password("vault")?;
        let vault = Database { name: "vault", role: "hub_vault", password: &password, max_connections: 20 };
        let password =
            |role: &str| secrets.database_password(role).map_err(|error| sqlx::Error::Configuration(error.into()));
        let home = Home::beside(admin, password, EVERYBODY)?;
        let vault = Vault::open(vault.pool(admin), &default_hub_name(), live.clone()).await?;
        Ok((vault, RestorePoints::new(&home, &live)))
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
