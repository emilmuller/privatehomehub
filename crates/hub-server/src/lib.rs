//! The Private Home Hub server as a library, so that tests can run a complete one.

mod access;
mod across;
mod addresses;
mod app;
mod approvals;
mod arrivals;
mod auth;
mod away;
mod children;
mod circles;
mod config;
mod control;
mod data;
mod databases;
mod diary;
mod emergency;
mod erase;
mod front;
mod hands;
mod install;
mod jobs;
mod live;
mod manage;
mod meetings;
mod nearby;
mod parts;
mod passkeys;
mod place;
mod program;
mod programs;
mod recovery;
mod relay;
mod restore;
mod run;
mod secrets;
mod set_up;
mod sign_ins;
mod silent;
mod site;
mod space;
mod start_by_itself;
mod throttle;
mod trial;
mod web_address;
mod wiki_data;
mod with_ai;
mod work;
mod workroom;

use std::{io, net::SocketAddr, path::Path, sync::Arc, time::Duration};

use anyhow::Context;
use axum_server::{Handle, tls_rustls::RustlsConfig};
use hands::Inside;
use hub_agent::Agents;
use hub_calendar::Calendars;
use hub_chat_ai::ChatAi;
use hub_crypto::recovery::Recovery;
use hub_home::{Entry, Home, Journal, PrivateHomes};
use hub_homes::Homes;
use hub_index::Index;
use hub_jobs::Jobs;
use hub_keeper::Update;
use hub_live::Live;
use hub_protocol::{HubKey, HubLink, RestorePoint, RestorePointReason, Role, normalize_username};
use hub_vault::VaultError;
use tokio::task::JoinHandle;
use uuid::Uuid;

pub use config::Config;
pub use control::stop;
#[cfg(windows)]
pub use install::wake;
pub use install::{Installed, Wishes, ensure_administrator, install, stop_kept, uninstall};
pub use program::{LOG, program};
pub use restore::restore_here;
pub use run::{End, run};
pub use start_by_itself::StartByItself;
pub use trial::{Trouble, first_questions};

use app::{About, App};
use databases::{Beside, Databases};
use nearby::Sign;
use parts::Ground;
use secrets::Secrets;

/// Where the link to set up a new hub waits for the app on the same computer.
const SETUP_LINK_FILE: &str = "setup-link.txt";
/// Where the secret for it is if an app has prepared the hub, see `hub_protocol::prepared`.
const SETUP_SECRET_FILE: &str = "setup-secret.txt";
/// Tells the app on the same computer which hub this is, also while it does not run. The key is no secret.
const KEY_FILE: &str = "hub-key.txt";
/// After a start, every open app asks for everything that it shows. The work of the hub itself begins after that.
const APPS_COME_BACK: Duration = Duration::from_secs(5);

/// A running hub.
pub struct Hub {
    pub address: SocketAddr,
    /// Where apps that somebody else made come in.
    pub apps_address: SocketAddr,
    pub key: HubKey,
    /// Set while the hub has no owner yet.
    pub setup_link: Option<HubLink>,
    handle: Handle<SocketAddr>,
    server: JoinHandle<io::Result<()>>,
    outside: JoinHandle<io::Result<()>>,
    /// These stop first, while the rest can still take what they have.
    first_jobs: Jobs,
    jobs: Jobs,
    app: App,
    journal: Journal,
    databases: Databases,
    inside: Arc<Inside>,
    /// Taken down when the hub stops.
    _sign: Option<Sign>,
}

impl Hub {
    /// The AI of the hub. Apps reach it over the network, this is for programs that contain a hub.
    pub fn chat_ai(&self) -> &ChatAi {
        &self.app.chat_ai
    }

    pub fn agents(&self) -> &Agents {
        &self.app.agents
    }

    pub async fn start(config: &Config) -> anyhow::Result<Self> {
        #[cfg(unix)]
        open_more_files();
        // Everything a hub is made of goes through this one. On the stack of whoever waits for it, that would be more
        // than the main thread of a program has room for on Windows.
        Box::pin(Self::put_together(config)).await
    }

    async fn put_together(config: &Config) -> anyhow::Result<Self> {
        let data = config.data()?;
        let programs = programs::of_this_hub();
        hub_backup::finish(&data)?;
        let secrets = Secrets::open(&data)?;
        if let Err(error) = hub_backup::settle_smart_home(&data, &secrets.backup_key()?) {
            tracing::error!("The restored smart home can't be used: {error:#}");
        }
        let identity = secrets.identity()?;

        // Taken first: if another hub is already running here, nothing else should be touched.
        let (listener, address) = listen(config.listen)?;
        let (apps_listener, apps_address) = listen(config.apps_listen)?;

        let live = Live::default();
        let mut databases = Databases::open(config, &data, &secrets, &live).await?;
        databases.take_charge();
        let about = Arc::new(About {
            key: identity.key(),
            configured: config.addresses.clone(),
            listen: address,
            setup_link_file: data.join(SETUP_LINK_FILE),
            setup_secret_file: data.join(SETUP_SECRET_FILE),
            any_password_in_browsers: config.any_password_in_browsers,
        });
        let setup_link = prepare_setup(&databases, &about).await?;
        let key = about.key.to_string();
        tokio::fs::write(data.join(KEY_FILE), &key).await?;
        hub_service::tell_all(KEY_FILE, &key)?;

        let journal = Journal::new(databases.home.clone(), databases.private_homes.clone());
        let tls = Arc::new(identity.server_config()?);
        let ground = Ground {
            config,
            data: &data,
            secrets: &secrets,
            identity: &identity,
            databases: &databases,
            live: &live,
            journal: &journal,
            tls: &tls,
            apps_address,
            programs: &programs,
        };
        let app = App::open(&ground, about).await?;
        let audiences = work::audiences(&databases, &app.chat_ai).await?;
        let router = app::router(&app);
        let outside = app::outside(&app, router.clone());
        let inside = Arc::new(Inside { router: router.clone(), vault: databases.vault.clone() });

        // Up to here nobody has used this hub, and none of its own work has begun. So this is the last moment at which
        // nothing would be lost if the version before had to come back.
        prove(&data, programs, &inside, &databases, &journal).await?;
        app.open_to_homes(config);
        app.agents.give_hands(inside.clone());
        app.away.start(router.clone()).await?;
        app.site.start().await?;
        app.front.start(outside.clone()).await;
        app.web_address.start().await?;

        let handle = Handle::new();
        let tls = RustlsConfig::from_config(tls);
        let outside = axum_server::from_tcp(apps_listener)?
            .handle(handle.clone())
            .serve(outside.into_make_service_with_connect_info::<SocketAddr>());
        let mut server = axum_server::from_tcp_rustls(listener, tls)?.handle(handle.clone());
        // An app has one connection for everything, so something large that has to wait must not hold up the rest.
        server.http_builder().http2().initial_connection_window_size(8 << 20);
        let server = server.serve(router.into_make_service_with_connect_info::<SocketAddr>());

        app.plugins.start();
        let sign = if config.unlisted || address.ip().is_loopback() {
            None
        } else {
            Sign::put_up(identity.key(), address.port())
                .inspect_err(|error| tracing::warn!(%error, "apps on this network cannot find the hub by themselves"))
                .ok()
        };
        live.expects_people(APPS_COME_BACK);
        let (first_jobs, jobs) = work::begin(app.clone(), &databases, journal.clone(), audiences).await?;
        Ok(Self {
            address,
            apps_address,
            key: identity.key(),
            setup_link,
            handle,
            server: tokio::spawn(server),
            outside: tokio::spawn(outside),
            first_jobs,
            jobs,
            app,
            journal,
            databases,
            inside,
            _sign: sign,
        })
    }

    /// Returns once a restored home waits to take the place of this one, which has no owner. The next start does that.
    pub async fn is_replaced(&self) {
        self.app.restore.is_ready().await;
    }

    /// What everyone at home shares.
    pub fn home(&self) -> &Home {
        &self.databases.home
    }

    /// What belongs only to some of the people on this hub.
    pub fn private_homes(&self) -> &PrivateHomes {
        &self.databases.private_homes
    }

    /// Homes that are connected with this one.
    pub fn homes(&self) -> &Homes {
        &self.app.homes
    }

    pub fn calendars(&self) -> &Calendars {
        &self.app.calendars
    }

    /// Everything that can be found.
    pub fn index(&self) -> &Index {
        &self.app.index
    }

    /// What does not work for the people who live here. A new version asks itself this before it lets anybody in, and
    /// the old one before it goes.
    pub async fn troubles(&self) -> anyhow::Result<Vec<Trouble>> {
        trial::troubles(&self.inside, &self.databases).await
    }

    /// Lets running requests finish, then closes the databases.
    pub async fn stop(self) -> anyhow::Result<()> {
        self.first_jobs.stop().await;
        self.app.chat_ai.stop().await;
        // The apps keep streams of events open for as long as these run. They would come back at once, and look at
        // everything again, if the door were still open.
        self.app.live.close();
        self.handle.graceful_shutdown(Some(Duration::from_secs(10)));
        self.app.agents.stop().await;
        self.jobs.stop().await;
        self.app.homes.stop().await;
        self.app.plugins.stop().await;
        self.app.away.stop().await;
        self.app.site.stop();
        self.app.web_address.stop().await;
        self.app.front.stop().await;
        let served = self.server.await?.and(self.outside.await?);
        self.app.wikis.close().await;
        self.journal.finish().await;
        self.databases.close().await?;
        served.context("the web server stopped with an error")
    }
}

/// A new version first shows that it works for the people who live here. If it doesn't, the one before comes back.
async fn prove(
    data: &Path,
    programs: Option<Update>,
    inside: &Inside,
    databases: &Databases,
    journal: &Journal,
) -> anyhow::Result<()> {
    match programs.filter(|programs| programs.is_on_trial(hub_release::VERSION, data)) {
        Some(programs) => {
            trial::is_no_worse(data, trial::troubles(inside, databases).await?)?;
            programs::is_proven(&programs, data)?;
            tracing::info!("Version {} works", hub_release::VERSION);
            let said = format!("Updated the hub to version {}", hub_release::VERSION);
            journal.write(None, Entry::hub("update", said)).await;
        }
        None => programs::write_shape(data)?,
    }
    restore::is_proven(data)
}

/// Connections and the indexes of a family are more files at once than some systems let a program have open at first. They
/// let it have more when it asks.
#[cfg(unix)]
fn open_more_files() {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};

    const ENOUGH: u64 = 65_536;
    let limit = getrlimit(Resource::Nofile);
    let wanted = limit.maximum.map_or(ENOUGH, |most| most.min(ENOUGH));
    if limit.current.is_some_and(|now| now < wanted) {
        let more = Rlimit { current: Some(wanted), maximum: limit.maximum };
        if let Err(error) = setrlimit(Resource::Nofile, more) {
            tracing::warn!(%error, "the hub cannot have as many files open as it might need");
        }
    }
}

fn listen(wanted: SocketAddr) -> anyhow::Result<(std::net::TcpListener, SocketAddr)> {
    let listener = std::net::TcpListener::bind(wanted)
        .with_context(|| format!("{wanted} is in use. Is the hub already running?"))?;
    listener.set_nonblocking(true)?;
    let address = listener.local_addr()?;
    Ok((listener, address))
}

async fn prepare_setup(databases: &Databases, about: &About) -> anyhow::Result<Option<HubLink>> {
    match databases.vault.claim_link(about.prepared()).await {
        Ok(secret) => {
            let link = about.link(secret);
            write_private(&about.setup_link_file, &link.to_string())?;
            Ok(Some(link))
        }
        Err(VaultError::LinkNotValid) => {
            about.is_set_up();
            Ok(None)
        }
        Err(error) => Err(error.into()),
    }
}

/// Writes a file only the current user can read. On Windows the user's folder already takes care of that.
fn write_private(path: &Path, text: &str) -> io::Result<()> {
    let _ = std::fs::remove_file(path);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    io::Write::write_all(&mut options.open(path)?, text.as_bytes())
}

/// How somebody gets back into their account with the hub's own computer.
#[derive(Debug)]
pub enum WayBack {
    Link(HubLink),
    /// Works once the hub was on for so many hours.
    Code {
        code: String,
        hours: u16,
    },
    /// Only they themselves and the contacts they chose can do that.
    OnlyTheirs,
}

/// Things to do on the hub's own computer, next to the running server or without it.
pub struct Maintenance {
    databases: Beside,
    about: About,
}

impl Maintenance {
    pub async fn open(config: &Config) -> anyhow::Result<Self> {
        let data = config.data()?;
        let secrets = Secrets::open(&data)?;
        let about = About {
            key: secrets.identity()?.key(),
            configured: config.addresses.clone(),
            listen: config.listen,
            setup_link_file: data.join(SETUP_LINK_FILE),
            setup_secret_file: data.join(SETUP_SECRET_FILE),
            any_password_in_browsers: config.any_password_in_browsers,
        };
        Ok(Self { databases: Beside::open(config, &data, &secrets).await?, about })
    }

    /// A way for someone who forgot their password to choose a new one.
    ///
    /// Whoever is at this computer must not get to what is private to somebody else with it. So it is only there for
    /// children, whose parents can do the same in the app, and for the owner, because nobody else could give them their
    /// hub back. The owner has days to deny it.
    pub async fn recover(&self, username: &str) -> anyhow::Result<WayBack> {
        let vault = &self.databases.vault;
        let username = normalize_username(username).map_err(|error| anyhow::anyhow!("the username {error}"))?;
        let (user, role) = vault
            .role_of(&username)
            .await?
            .ok_or_else(|| anyhow::anyhow!("there's no account with the username {username}"))?;
        match role {
            Role::Child => Ok(WayBack::Link(self.about.link(vault.recover_link(&username, None).await?.0))),
            Role::Owner => {
                let (code, recovery) = Recovery::new_to_tell(&self.about.key);
                let hours = vault.recovery_code_on_hub(user, recovery.proof()).await?;
                Ok(WayBack::Code { code, hours })
            }
            _ => Ok(WayBack::OnlyTheirs),
        }
    }

    pub async fn restore_points(&self) -> anyhow::Result<Vec<RestorePoint>> {
        Ok(self.databases.restore_points.list().await?)
    }

    pub async fn create_restore_point(&self, label: &str) -> anyhow::Result<RestorePoint> {
        Ok(self.databases.restore_points.create(label, RestorePointReason::Manual).await?)
    }

    pub async fn restore(&self, id: Uuid) -> anyhow::Result<RestorePoint> {
        Ok(self.databases.restore_points.restore(id).await?)
    }

    pub async fn close(self) -> anyhow::Result<()> {
        self.databases.close().await
    }
}
