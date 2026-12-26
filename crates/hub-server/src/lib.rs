//! The Private Home Hub server as a library, so that tests can run a complete one.

mod access;
mod across;
mod addresses;
mod app;
mod arrivals;
mod auth;
mod away;
mod circles;
mod config;
mod control;
mod data;
mod databases;
mod diary;
mod emergency;
mod erase;
mod hands;
mod install;
mod jobs;
mod live;
mod manage;
mod meetings;
mod nearby;
mod passkeys;
mod place;
mod program;
mod programs;
mod restore;
mod run;
mod secrets;
mod set_up;
mod space;
mod start_by_itself;
mod throttle;
mod trial;
mod wiki_data;

use std::{
    io,
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, OnceLock},
    time::Duration,
};

use anyhow::Context;
use axum_server::{Handle, tls_rustls::RustlsConfig};
use futures::future::BoxFuture;
use hands::Inside;
use hub_accounts::{Accounts, Connections, PartOfHub};
use hub_add_ons::AddOns;
use hub_agent::{Agents, Arrival, AskError, Heard, Occasion, Wrote};
use hub_apps::{Apps, Door};
use hub_atlas::Atlas;
use hub_backup::Backups;
use hub_calendar::{Calendars, Viewer};
use hub_changes::{Deleted, History};
use hub_chat_ai::ChatAi;
use hub_connectors::Connectors;
use hub_contacts::{Contacts, Ties};
use hub_day::Days;
use hub_facts::Facts;
use hub_features::Features;
use hub_files::{Files, SharedAlbums, SharedFiles};
use hub_front::Fronts;
use hub_home::{Asking, Entry, Journal, PrivateHome, PrivateHomes};
use hub_homes::Homes;
use hub_index::Index;
use hub_internet::Internet;
use hub_libraries::Libraries;
use hub_live::{Live, To};
use hub_mail::Mail;
use hub_messages::Messages;
use hub_notice::Notices;
use hub_papers::{Papers, Reader};
use hub_plugins::Plugins;
use hub_posts::{News, Posts, Written};
use hub_protocol::{
    Audience, HubKey, HubLink, POSTS, RestorePoint, RestorePointReason,
    ai::{Absence, Autonomy},
    normalize_username,
    notices::{Thing, ThingKind},
    wiki::{Topic, WikiSuggestion},
};
use hub_screens::{Screens, Things};
use hub_skills::Skills;
use hub_sources::Sources;
use hub_to_dos::ToDos;
use hub_updates::Updates;
use hub_vault::{Vault, VaultError};
use hub_weather::{NightSky, WeatherService};
use hub_web::Gate;
use hub_wiki::{Ask, SharedPages, Wikis};
use jiff::{SignedDuration, Timestamp};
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

use across::ThroughContacts;
use app::{About, App};
use away::Away;
use databases::Databases;
use diary::{HomeDiary, PhotoJudge};
use jobs::{CrashNotices, Crashes, Jobs};
use nearby::Sign;
use restore::Restore;
use secrets::Secrets;

/// Where the link to set up a new hub waits for the app on the same computer.
const SETUP_LINK_FILE: &str = "setup-link.txt";
/// Tells the app on the same computer which hub this is, also while it does not run. The key is no secret.
const KEY_FILE: &str = "hub-key.txt";

/// How far the UDP port for devices that are not at home is from the port for those that are. The one next to that
/// belongs to other homes.
const AWAY_PORT: u16 = 10;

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
    calendars: Calendars,
    agents: Agents,
    updates: Updates,
    plugins: Plugins,
    index: Index,
    wikis: Wikis,
    homes: Homes,
    away: Away,
    chat_ai: ChatAi,
    live: Live,
    journal: Journal,
    databases: Databases,
    inside: Arc<Inside>,
    restore: Arc<Restore>,
    /// Taken down when the hub stops.
    _sign: Option<Sign>,
}

impl Hub {
    /// The AI of the hub. Apps reach it over the network, this is for programs that contain a hub.
    pub fn chat_ai(&self) -> &ChatAi {
        &self.chat_ai
    }

    pub fn agents(&self) -> &Agents {
        &self.agents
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
        let identity = secrets.identity()?;
        let passwords = secrets.passwords(&identity)?;
        let passkeys = passkeys::Passkeys::new(&identity.key())?;

        // Taken first: if another hub is already running here, nothing else should be touched.
        let (listener, address) = listen(config.listen)?;
        let (apps_listener, apps_address) = listen(config.apps_listen)?;
        let door = Door::new(&config.apps_addresses, apps_address)?;

        let live = Live::default();
        let mut databases = Databases::open(config, &data, &secrets, &live).await?;
        databases.take_charge();
        let about = Arc::new(About {
            key: identity.key(),
            configured: config.addresses.clone(),
            listen: address,
            setup_link_file: data.join(SETUP_LINK_FILE),
        });
        let setup_link = prepare_setup(&databases, &about).await?;
        let key = about.key.to_string();
        tokio::fs::write(data.join(KEY_FILE), &key).await?;
        hub_service::tell_all(KEY_FILE, &key)?;

        let era = hub_backup::era(&data)?;
        let store = hub_backup::open_store(&data).await?;
        let journal = Journal::new(databases.home.clone(), databases.private_homes.clone());
        let homes = Homes::open(
            databases.homes.clone(),
            databases.vault.clone(),
            (databases.home.clone(), databases.private_homes.circles().clone(), journal.clone()),
            live.clone(),
            secrets.identity()?,
            secrets.bridge()?,
            config.how_far(address.port()),
        )
        .await?;
        let from_others = hub_blobs::Folder { path: data.join("cache/from-other-homes") };
        let from_others = hub_blobs::PlaceConfig::Folder(from_others);
        let from_others = hub_blobs::Store::open(&from_others, data.join("uploads")).await?;
        // What earlier versions kept outside of PostgreSQL to search in.
        let _ = tokio::fs::remove_dir_all(data.join("index")).await;
        let index = Index::new();
        let models = config.models.clone().unwrap_or_else(|| data.join("models"));
        let ties = Ties::open(databases.contacts.clone()).await?;
        let contacts = Contacts::new(databases.home.clone(), databases.private_homes.clone(), ties);
        let files = Files::open(
            databases.files.clone(),
            databases.vault.clone(),
            store,
            from_others,
            secrets.files_key()?,
            databases.home.clone(),
            homes.clone(),
            databases.private_homes.clone(),
            contacts.clone(),
            databases.restore_points.clone(),
            hub_files::Models {
                folder: models.clone(),
                search: !config.no_photo_search,
                read: !config.no_photo_reading,
                hear: !config.no_transcription,
            },
            index.clone(),
            live.clone(),
            journal.clone(),
            era.id,
        )
        .await?;

        let weather = WeatherService::open(
            data.join("weather"),
            config.weather_service.as_deref().map(hub_weather::Services::all_at).unwrap_or_default(),
            databases.home.clone(),
            databases.vault.clone(),
            live.clone(),
            journal.clone(),
        )?;
        // Only one, because each writes all of it.
        let safe = secrets.safe()?;
        let search_models = hub_search_models::Models::open(hub_search_models::Setup {
            file: secrets.search_settings(),
            folder: models.clone(),
            runs_models: !config.no_search_model,
            safe: safe.clone(),
            index: index.clone(),
        })?;
        let plugins = Plugins::open(
            databases.plugins.clone(),
            safe.clone(),
            databases.home.clone(),
            live.clone(),
            !config.allow_local_web,
        )
        .await?;
        let connectors = Connectors::open(hub_connectors::Setup {
            safe: safe.clone(),
            is_in: {
                let circles = databases.private_homes.circles().clone();
                Arc::new(move |circle, person| circles.for_person(circle, person).is_some())
            },
            live: live.clone(),
            folder: data.join("connectors"),
            only_public: !config.allow_local_web,
            page: Some(hub_connectors::PAGE.into()),
            registry: hub_connectors::REGISTRY.into(),
        })?;
        let libraries = Libraries::open(databases.libraries.clone(), data.join("libraries")).await?;
        let screens = Screens::new(
            databases.home.clone(),
            databases.private_homes.clone(),
            plugins.clone(),
            homes.clone(),
            live.clone(),
            libraries.clone(),
            journal.clone(),
        );
        let calendar_providers = hub_calendar::Providers::new(vec![
            Arc::new(screens.clone()),
            Arc::new(weather.clone()),
            Arc::new(NightSky::new(weather.clone())),
            Arc::new(files.clone()),
        ]);
        let atlas = Atlas::new(data.join("map"), config.map.clone(), Some(journal.clone()))?;
        let internet = Internet::new(!config.allow_local_web)?;
        // Only one, because somebody may be signing in to one of them.
        let outside_accounts = Accounts::new(safe.clone(), internet.clone(), config.sign_in_service.clone());
        let wikis = Wikis::open(
            databases.wiki.clone(),
            &databases.accounts,
            databases.private_homes.circles().clone(),
            index.clone(),
            internet.clone(),
            live.clone(),
        )
        .await?;
        hub_wiki::add_to(&index, &wikis);
        // The parts that notice something are added below, once they are there.
        let notices = Notices::new(databases.private_homes.clone(), live.clone());
        let to_dos = ToDos::new(databases.home.clone(), databases.private_homes.clone(), live.clone());
        // Mail reads what is new with the help of the assistant, so it comes later.
        let mail_there: Arc<OnceLock<Mail>> = Arc::default();
        let agents = Agents::new(hub_agent::Setup {
            settings_file: secrets.ai_settings(),
            era: era.clone(),
            safe: safe.clone(),
            accounts: outside_accounts.clone(),
            home: databases.home.clone(),
            restore_points: databases.restore_points.clone(),
            databases: databases.accounts.clone(),
            private_homes: databases.private_homes.clone(),
            live: live.clone(),
            journal: journal.clone(),
            only_public_web: !config.allow_local_web,
            browser_folder: data.join("browser"),
            calendar_providers: calendar_providers.clone(),
            ties: contacts.ties().clone(),
            files: files.clone(),
            atlas: atlas.clone(),
            has_mail: {
                let accounts = outside_accounts.clone();
                Box::new(move |user| hub_mail::is_used_by(&accounts, user))
            },
            on_levels: {
                let (mail, live) = (mail_there.clone(), live.clone());
                Box::new(move |user| {
                    // Whether the assistant can say how long a note stays may be another matter now.
                    live.tell(To::User(user), POSTS);
                    if let Some(mail) = mail.get() {
                        mail.levels_changed(user);
                    }
                })
            },
            devices: {
                let vault = databases.vault.clone();
                Box::new(move |user| {
                    let vault = vault.clone();
                    Box::pin(async move { Ok(vault.devices(user, Uuid::nil()).await?) })
                })
            },
            people: {
                let (home, vault) = (databases.home.clone(), databases.vault.clone());
                Box::new(move || {
                    let (home, vault) = (home.clone(), vault.clone());
                    Box::pin(async move { manage::everybody(&home, &vault).await })
                })
            },
            plugins: plugins.clone(),
            connectors: connectors.clone(),
            homes: homes.clone(),
            screens: screens.clone(),
            libraries: libraries.clone(),
            index: index.clone(),
            wikis: wikis.clone(),
            to_dos: to_dos.clone(),
            notices: notices.clone(),
        })?;
        files.set_diary(Arc::new(HomeDiary {
            home: databases.home.clone(),
            private_homes: databases.private_homes.clone(),
            vault: databases.vault.clone(),
            providers: calendar_providers.clone(),
            ties: contacts.ties().clone(),
        }));
        files.set_judge(Arc::new(PhotoJudge {
            agents: agents.clone(),
            vault: databases.vault.clone(),
            private_homes: databases.private_homes.clone(),
        }));
        let messages = Messages::open(
            databases.messages.clone(),
            databases.vault.clone(),
            databases.home.clone(),
            homes.clone(),
            identity.key(),
            era.clone(),
            live.clone(),
            hub_messages::Files { store: files.store().clone(), key: secrets.chat_files_key()? },
            config.for_guests(secrets.guests()?),
        )
        .await?;
        let chat_ai = ChatAi::open(
            messages.clone(),
            agents.clone(),
            databases.vault.clone(),
            live.clone(),
            identity.key(),
            secrets.ai_account()?,
            &data.join("ai-chats"),
        )
        .await?;
        let accounts = databases.vault.owners().await?;
        // Before anybody begins to work for them.
        let resting = databases.vault.owners_of_removed().await?;
        for (user, _) in &resting {
            outside_accounts.set_resting(*user, true);
            connectors.set_resting(*user, true);
        }
        let backups = Backups::open(
            data.clone(),
            files.clone(),
            vec![Box::new(messages.clone())],
            databases.snapshots(),
            secrets.backup_key()?,
            era.clone(),
            live.clone(),
            journal.clone(),
        )?;

        let calendars = Calendars::new(
            databases.home.clone(),
            databases.private_homes.clone(),
            homes.clone(),
            internet.clone(),
            (calendar_providers, contacts.ties().clone()),
            outside_accounts.clone(),
            live.clone(),
            journal.clone(),
        );

        let papers = Papers::new(
            databases.home.clone(),
            databases.private_homes.clone(),
            files.clone(),
            calendars.clone(),
            to_dos.clone(),
            letter_reader(agents.clone()),
        );
        let facts = Facts::new(databases.home.clone(), databases.private_homes.clone());
        let mail = Mail::new(hub_mail::Setup {
            era,
            databases: databases.accounts.clone(),
            accounts: outside_accounts.clone(),
            internet: internet.clone(),
            home: databases.home.clone(),
            files: files.clone(),
            papers: papers.clone(),
            calendars: calendars.clone(),
            index: index.clone(),
            live: live.clone(),
            journal: journal.clone(),
            contacts: contacts.clone(),
            to_dos: to_dos.clone(),
            has_ai: Box::new({
                let agents = agents.clone();
                move || agents.is_ready()
            }),
            sorter: mail_reader(agents.clone(), databases.vault.clone(), true),
            writer: mail_reader(agents.clone(), databases.vault.clone(), false),
            tasks: tasks(agents.clone(), databases.vault.clone()),
            person: person(databases.vault.clone()),
            handler: Box::new(MailHandler {
                agents: agents.clone(),
                vault: databases.vault.clone(),
                wikis: wikis.clone(),
            }),
            pretend: config.mail_service.clone(),
        })?;
        let _ = mail_there.set(mail.clone());
        wikis.add_topics(Arc::new(mail.clone()));
        wikis.show_data(Arc::new(wiki_data::OnPages(screens.clone())));
        let posts = Posts::open(hub_posts::Setup {
            pool: databases.posts.clone(),
            home: databases.home.clone(),
            private_homes: databases.private_homes.clone(),
            homes: homes.clone(),
            files: files.clone(),
            index: index.clone(),
            live: live.clone(),
            is_read: Box::new({
                let agents = agents.clone();
                move || agents.reads_along()
            }),
            ask: Box::new({
                let (agents, vault) = (agents.clone(), databases.vault.clone());
                move |person, system, facts| {
                    let (agents, vault) = (agents.clone(), vault.clone());
                    Box::pin(async move {
                        let owner = vault.owners().await.ok()?.into_iter().find(|(_, known)| *known == person)?;
                        let occasion = Occasion::new(Some(owner.0), "wall", "Read a note on the wall")
                            .because("To remove it automatically when it's over");
                        agents.ask_briefly_for(owner, &occasion, system, facts).await
                    })
                }
            }),
            tell: tell_the_assistant(agents.clone()),
        })
        .await?;
        wikis.add_topics(Arc::new(posts.clone()));
        index.add(Arc::new(files.clone()));
        index.add(Arc::new(posts.clone()));
        let calls = messages.clone();
        let updates = Updates::open(hub_updates::Setup {
            source: config.updates_from()?,
            programs: programs.clone().filter(|_| config.kept),
            data: data.clone(),
            left_out: programs::LEFT_OUT,
            home: databases.home.clone(),
            journal: journal.clone(),
            live: live.clone(),
            is_busy: Box::new(move || {
                let calls = calls.clone();
                Box::pin(async move { calls.has_calls().await })
            }),
            room: |folder| hub_backup::free(folder).ok().flatten(),
        })?;
        let days = Days::new(hub_day::Setup {
            home: databases.home.clone(),
            private_homes: databases.private_homes.clone(),
            vault: databases.vault.clone(),
            calendars: calendars.clone(),
            weather: weather.clone(),
            notices: notices.clone(),
            has_ai: Box::new({
                let agents = agents.clone();
                move || agents.is_ready()
            }),
            ask: Box::new({
                let agents = agents.clone();
                move |who: Viewer, purpose: hub_day::Purpose, system, facts| {
                    let agents = agents.clone();
                    Box::pin(async move {
                        let hub_day::Purpose { title, reason } = purpose;
                        let occasion = Occasion::new(Some(who.user), title, title).because(reason);
                        agents.ask_briefly_for((who.user, who.person), &occasion, system, facts).await
                    })
                }
            }),
        });
        let parts: Vec<Arc<dyn PartOfHub>> =
            vec![Arc::new(mail.clone()), Arc::new(calendars.clone()), Arc::new(agents.clone())];
        let connections = Connections::new(outside_accounts, parts, live.clone());
        notices.add(connections.clone());
        notices.add(days.clone());
        screens.keep_personal_in(agents.personal());
        notices.add(screens.clone());
        notices.add(papers.clone());
        notices.add(mail.clone());
        notices.add(contacts.clone());
        notices.add(wikis.clone());
        notices.add(plugins.clone());
        notices.add(weather.clone());
        notices.add(space::DiskSpace::new(databases.vault.clone(), backups.clone()));
        notices.add(set_up::SetUp { home: databases.home.clone(), vault: databases.vault.clone() });
        notices.add(emergency::EmergencyRequests { vault: databases.vault.clone(), home: databases.home.clone() });
        notices.add(hub_backup::Watch { backups: backups.clone(), vault: databases.vault.clone() });
        let crashes = Crashes::new(live.clone());
        notices.add(CrashNotices { crashes: crashes.clone(), vault: databases.vault.clone() });
        let fronts = Fronts::new(hub_front::Setup {
            vault: databases.vault.clone(),
            private_homes: databases.private_homes.clone(),
            has_ai: Box::new({
                let agents = agents.clone();
                move || agents.is_ready()
            }),
            ask: Box::new({
                let agents = agents.clone();
                move |user, person, system, facts| {
                    let agents = agents.clone();
                    let occasion = Occasion::new(Some(user), "home page", "Arranged the Home page")
                        .because("Something on Home changed");
                    Box::pin(async move { agents.ask_briefly_for((user, person), &occasion, system, facts).await })
                }
            }),
            left_out: Box::new({
                let screens = screens.clone();
                move |user, person| {
                    let screens = screens.clone();
                    Box::pin(async move { screens.left_out(user, person).await.map_err(|error| error.to_string()) })
                }
            }),
        });
        let features = Features::new(hub_features::Setup {
            home: databases.home.clone(),
            private: databases.private_homes.clone(),
            internet: internet.clone(),
            journal: journal.clone(),
            repository: match config.updates_from()? {
                hub_release::Source::GitHub(project) => {
                    Some(hub_features::Repository::new(project, config.issue_service.as_deref()))
                }
                _ => None,
            },
            version: this_version(&updates),
            friends: Box::new({
                let homes = homes.clone();
                move || homes.connected().into_iter().map(|home| home.name).collect()
            }),
            accounts: Box::new({
                let vault = databases.vault.clone();
                move || {
                    let vault = vault.clone();
                    Box::pin(async move { by_charge(&vault).await })
                }
            }),
            ask: Box::new({
                let agents = agents.clone();
                move |who, system, question| {
                    let agents = agents.clone();
                    let occasion = Occasion::new(Some(who.user), "feature requests", "Compared feature requests");
                    Box::pin(async move {
                        agents.ask_briefly_for((who.user, who.person), &occasion, system, question).await
                    })
                }
            }),
        });
        notices.add(features.clone());
        let add_ons = AddOns::open(hub_add_ons::Setup {
            pool: databases.add_ons.clone(),
            home: databases.home.clone(),
            restore_points: databases.restore_points.clone(),
            private: databases.private_homes.clone(),
            homes: homes.clone(),
            screens: screens.clone(),
            features: features.clone(),
            libraries: libraries.clone(),
            live: live.clone(),
            is_owner: Box::new({
                let vault = databases.vault.clone();
                move |user| {
                    let vault = vault.clone();
                    Box::pin(async move {
                        vault.owners().await.is_ok_and(|owners| owners.iter().any(|(owner, _)| *owner == user))
                    })
                }
            }),
        })
        .await?;
        notices.add(add_ons.clone());
        fronts.add(days.clone());
        fronts.add(notices.clone());
        fronts.add(weather.clone());
        fronts.add(plugins.clone());
        fronts.add(screens.clone());
        fronts.add(files.clone());
        fronts.add(posts.clone());
        let sources = Sources::open(databases.sources.clone(), safe, files.clone(), live.clone()).await?;
        resting.iter().for_each(|(user, _)| sources.set_resting(*user, true));
        // Last, because it leaves out what the others tell about.
        index.add(Arc::new(mail.clone()));
        let across = Arc::new(ThroughContacts(contacts.clone()));
        index.add_homes(databases.home.clone(), databases.private_homes.clone(), across);
        let tls = Arc::new(identity.server_config()?);
        let away = Away::new(
            secrets.away()?,
            config.how_far(address.port().checked_add(AWAY_PORT).unwrap_or_default()),
            tls.clone(),
            databases.vault.clone(),
            live.clone(),
        );
        let readers = readers(&databases).await?;
        let audiences = audiences(&databases, &chat_ai).await?;
        if let Err(error) = hub_screens::move_in(&databases.home, Audience::Home).await {
            tracing::warn!(%error, "the home begins without the screens every home has");
        }

        let restore = Arc::new(Restore::new(data.clone()));

        let app = App {
            gate: Gate::new(databases.vault.clone()),
            vault: databases.vault.clone(),
            home: databases.home.clone(),
            private_homes: databases.private_homes.clone(),
            restore_points: databases.restore_points.clone(),
            files: files.clone(),
            backups: backups.clone(),
            calendars: calendars.clone(),
            connections,
            contacts: contacts.clone(),
            facts,
            features: features.clone(),
            add_ons: add_ons.clone(),
            history: History::new(
                databases.home.clone(),
                databases.private_homes.clone(),
                vec![
                    Arc::new(agents.clone()),
                    Arc::new(mail.clone()),
                    Arc::new(files.clone()),
                    Arc::new(hub_wiki::Edited { wikis: wikis.clone(), family: databases.home.clone() }),
                    Arc::new(Deleted { trash: agents.clone(), family: databases.home.clone() }),
                    Arc::new(Deleted { trash: posts.clone(), family: databases.home.clone() }),
                    Arc::new(Deleted { trash: files.clone(), family: databases.home.clone() }),
                ],
            ),
            screens: screens.clone(),
            agents: agents.clone(),
            messages: messages.clone(),
            chat_ai: chat_ai.clone(),
            papers: papers.clone(),
            to_dos: to_dos.clone(),
            mail: mail.clone(),
            posts: posts.clone(),
            notices,
            fronts: fronts.clone(),
            days: days.clone(),
            sources: sources.clone(),
            skills: Skills::new(internet.clone(), connectors.clone())?,
            connectors,
            plugins: plugins.clone(),
            homes: homes.clone(),
            away: away.clone(),
            apps: Apps::new(databases.vault.clone(), door, app::AREAS.to_vec(), !config.allow_local_web)?,
            live: live.clone(),
            map: place::Map::new(journal.clone())?,
            atlas,
            index: index.clone(),
            search_models: search_models.clone(),
            wikis: wikis.clone(),
            weather: weather.clone(),
            updates: updates.clone(),
            start_by_itself: StartByItself::of(config)?.map(Arc::new),
            passwords: Arc::new(passwords),
            logins: Arc::default(),
            arrivals: Arc::default(),
            restore: restore.clone(),
            passkeys: Arc::new(passkeys),
            about,
        };
        let (between_homes, about_this_hub) = app::between_homes(&app);
        let (between_homes, about_this_hub) = match config.between_homes {
            Some(change) => change(between_homes, about_this_hub),
            None => (between_homes, about_this_hub),
        };
        let outside = app::outside(&app).into_make_service();
        let router = app::router(&app);
        let inside = Arc::new(Inside { router: router.clone(), vault: databases.vault.clone() });
        // Up to here nobody has used this hub, and none of its own work has begun. So this is the last moment at which
        // nothing would be lost if the version before had to come back.
        match programs.filter(|programs| programs.is_on_trial(hub_release::VERSION, &data)) {
            Some(programs) => {
                trial::is_no_worse(&data, trial::troubles(&inside, &databases).await?)?;
                programs::is_proven(&programs, &data)?;
                tracing::info!("Version {} works", hub_release::VERSION);
                let said = format!("Updated the hub to version {}", hub_release::VERSION);
                journal.write(None, Entry::hub("update", said)).await;
            }
            None => programs::write_shape(&data)?,
        }
        restore::is_proven(&data)?;
        homes.opens(between_homes, about_this_hub);
        homes.offers(vec![
            Arc::new(calendars.clone()),
            Arc::new(SharedAlbums(files.clone())),
            Arc::new(SharedFiles(files.clone())),
            Arc::new(screens.clone()),
            Arc::new(contacts),
            Arc::new(Things(screens.clone())),
            Arc::new(SharedPages { wikis: wikis.clone(), home: databases.home.clone() }),
        ]);
        agents.give_hands(inside.clone());
        away.start(router.clone()).await?;
        let service = router.into_make_service_with_connect_info::<SocketAddr>();
        let handle = Handle::new();
        let tls = RustlsConfig::from_config(tls);
        let outside = axum_server::from_tcp(apps_listener)?.handle(handle.clone()).serve(outside);
        let mut server = axum_server::from_tcp_rustls(listener, tls)?.handle(handle.clone());
        // An app has one connection for everything, so something large that has to wait must not hold up the rest.
        server.http_builder().http2().initial_connection_window_size(8 << 20);
        let server = server.serve(service);

        plugins.start();
        let sign = if config.unlisted || address.ip().is_loopback() {
            None
        } else {
            Sign::put_up(identity.key(), address.port())
                .inspect_err(|error| tracing::warn!(%error, "apps on this network cannot find the hub by themselves"))
                .ok()
        };

        // The names are those of the pages in the app.
        let mut first_jobs = Jobs::new(&crashes);
        first_jobs.keep(
            "Storage and backup",
            (
                databases.home.clone(),
                databases.restore_points.clone(),
                databases.private_homes.clone(),
                journal.clone(),
            ),
            |(home, points, private, journal)| {
                automatic_restore_points(PrivateHome { home, restore_points: points }, private, journal)
            },
        );
        first_jobs.keep("Calendar", calendars.clone(), Calendars::keep_up);
        first_jobs.keep("Calendar", calendars.clone(), Calendars::keep_in_line);
        first_jobs.keep("Calendar", calendars.clone(), Calendars::keep_in_touch);
        first_jobs.keep("Calendar", (app.clone(), databases.private_homes.circles().clone()), |(app, circles)| {
            meetings::follow(app.calendars, app.messages, app.vault, circles, app.live)
        });
        first_jobs.keep("Weather", weather, WeatherService::keep_up);
        first_jobs.keep("Pages", screens.clone(), Screens::hear_from_homes);
        first_jobs.keep("Pages", app.clone(), |app| app.screens.keep_rules(app.live, app.vault));
        first_jobs.keep("Photos", files, Files::work);
        first_jobs.keep("Assistant", (agents.clone(), accounts), |(agents, accounts)| agents.resume(accounts));
        first_jobs.keep("Assistant", app.clone(), |app| tell_about_models(app.agents, app.vault));
        first_jobs.keep("Assistant", agents.clone(), Agents::listen_to_what_happens);
        first_jobs.keep("Assistant", chat_ai.clone(), ChatAi::work);
        let mut jobs = Jobs::new(&crashes);
        jobs.keep("Storage and backup", backups, Backups::work);
        jobs.keep("Messages", messages, Messages::work);
        jobs.keep("Home", days, Days::work);
        jobs.keep("Home", fronts, Fronts::work);
        jobs.keep("Document reading", (papers, readers), |(papers, readers)| papers.work(readers));
        jobs.keep("Mail", mail, Mail::work);
        jobs.keep("Posts", posts, Posts::work);
        jobs.keep("Photos", sources, Sources::work);
        jobs.keep("Updates", updates.clone(), Updates::work);
        jobs.keep("Customize", features, Features::work);
        jobs.keep("Customize", add_ons, AddOns::work);
        jobs.keep("Other homes", homes.clone(), Homes::work);
        jobs.keep("Search", (index.clone(), audiences, live.clone()), |(index, audiences, live)| {
            index.work(audiences, live)
        });
        jobs.keep("Search", search_models, hub_search_models::Models::work);
        jobs.keep("Wiki", wikis.clone(), Wikis::work);
        jobs.keep("Sign-in and security", databases.vault.clone(), emergency::count_hours);
        jobs.keep("People", app.clone(), circles::sweep);
        jobs.keep("Sign-in and security", app, erase::go_on);

        Ok(Self {
            _sign: sign,
            address,
            apps_address,
            key: identity.key(),
            setup_link,
            handle,
            server: tokio::spawn(server),
            outside: tokio::spawn(outside),
            first_jobs,
            jobs,
            calendars,
            agents,
            updates,
            index,
            wikis,
            homes,
            plugins,
            away,
            chat_ai,
            live,
            journal,
            databases,
            inside,
            restore,
        })
    }

    /// Returns once a restored home waits to take the place of this one, which has no owner. The next start does that.
    pub async fn is_replaced(&self) {
        self.restore.is_ready().await;
    }

    /// The private databases of the people on this hub.
    pub fn private_homes(&self) -> &PrivateHomes {
        &self.databases.private_homes
    }

    /// Homes that are connected with this one.
    pub fn homes(&self) -> &Homes {
        &self.homes
    }

    pub fn calendars(&self) -> &Calendars {
        &self.calendars
    }

    /// Everything that can be found.
    pub fn index(&self) -> &Index {
        &self.index
    }

    /// What does not work for the people who live here. A new version asks itself this before it lets anybody in, and
    /// the old one before it goes.
    pub async fn troubles(&self) -> anyhow::Result<Vec<Trouble>> {
        trial::troubles(&self.inside, &self.databases).await
    }

    /// Lets running requests finish, then closes the databases.
    pub async fn stop(self) -> anyhow::Result<()> {
        self.first_jobs.stop().await;
        self.chat_ai.stop().await;
        // The apps keep streams of events open for as long as these run. They would come back at once, and look at
        // everything again, if the door were still open.
        self.live.close();
        self.handle.graceful_shutdown(Some(Duration::from_secs(10)));
        self.agents.stop().await;
        self.jobs.stop().await;
        self.homes.stop().await;
        self.plugins.stop().await;
        self.away.stop().await;
        let served = self.server.await?.and(self.outside.await?);
        self.wikis.close().await;
        self.journal.finish().await;
        self.databases.close().await?;
        served.context("the web server stopped with an error")
    }
}

/// What this program can do is in the release notes. Who builds it from source has none, but the program has an age.
fn this_version(updates: &Updates) -> hub_features::Version {
    let name = hub_release::VERSION.into();
    let release = updates.this();
    let built = || std::env::current_exe()?.metadata()?.modified();
    let made = match &release {
        Some(release) => Some(release.made),
        None => built().ok().and_then(|at| at.try_into().ok()),
    };
    hub_features::Version { name, made, news: release.map(|release| release.news).unwrap_or_default() }
}

/// Everybody with an account, those who take care of the hub first.
async fn by_charge(vault: &Vault) -> anyhow::Result<Vec<Asking>> {
    let in_charge = vault.in_charge().await?;
    let mut all = vault.owners().await?;
    all.sort_by_key(|one| !in_charge.contains(one));
    Ok(all.into_iter().map(|(user, person)| Asking { user, person }).collect())
}

/// The model that reads letters is the one of the AI chat, but it gets none of its tools.
fn letter_reader(agents: Agents) -> Box<hub_papers::AskFor> {
    Box::new(move |reader, system, tools, messages| {
        let agents = agents.clone();
        Box::pin(async move {
            let occasion = Occasion::new(Some(reader.user), "letter", "Read a document from Papers")
                .because("To find the events, reminders and tasks in it");
            let who = (reader.user, reader.person);
            match agents.ask_for(who, false, &occasion, system, tools, messages).await {
                Err(AskError::Ai(error)) => Err(error.into()),
                other => Ok(other?.reply),
            }
        })
    })
}

/// Asks the model that the owner of a mail has chosen. Sorting is a small job that comes up many times a day.
fn mail_reader(agents: Agents, vault: Vault, is_small: bool) -> Box<hub_mail::Ask> {
    Box::new(move |user, purpose, system, tools, messages| {
        let (agents, vault) = (agents.clone(), vault.clone());
        Box::pin(async move {
            let owner = vault.owners().await?.into_iter().find(|(known, _)| *known == user);
            let owner = owner.context("there is no such account")?;
            let occasion = Occasion::new(Some(user), purpose.key(), purpose.title);
            let occasion = match purpose.reason {
                Some(reason) => occasion.because(reason),
                None => occasion,
            };
            match agents.ask_for(owner, is_small, &occasion, system, tools, messages).await {
                Err(AskError::Ai(error)) => Err(error.into()),
                other => {
                    let hub_agent::Answered { reply, by, request, .. } = other?;
                    Ok(hub_mail::Answered { reply, purpose: purpose.title, by, request })
                }
            }
        })
    })
}

fn tasks(agents: Agents, vault: Vault) -> Box<hub_mail::AskTask> {
    Box::new(move |user, task| {
        let (agents, vault) = (agents.clone(), vault.clone());
        Box::pin(async move {
            let owner = vault.owners().await?.into_iter().find(|(known, _)| *known == user);
            let (user, person) = owner.context("there is no such account")?;
            agents.task(user, person, task).await
        })
    })
}

/// Lets the AI handle new mail, where people have turned that on.
struct MailHandler {
    agents: Agents,
    vault: Vault,
    wikis: Wikis,
}

/// Of an address that the hub puts into a sentence.
const LONGEST_ADDRESS: usize = 100;

impl MailHandler {
    async fn owner(&self, user: Uuid) -> anyhow::Result<(Uuid, Uuid)> {
        let owner = self.vault.owners().await?.into_iter().find(|(known, _)| *known == user);
        owner.context("there is no such account")
    }
}

impl hub_mail::Handler for MailHandler {
    fn autonomy(&self, user: Uuid, mailbox: Uuid) -> BoxFuture<'_, anyhow::Result<Autonomy>> {
        Box::pin(async move {
            let (user, person) = self.owner(user).await?;
            self.agents.autonomy(user, person, &Topic::mail_account(mailbox)).await
        })
    }

    fn since(&self, user: Uuid, mailbox: Uuid) -> BoxFuture<'_, anyhow::Result<Option<Timestamp>>> {
        Box::pin(async move {
            let (user, person) = self.owner(user).await?;
            self.agents.handles(user, person, &Topic::mail_account(mailbox)).await
        })
    }

    fn take(&self, user: Uuid, mailbox: Uuid, mails: Vec<hub_mail::Handed>) -> BoxFuture<'_, anyhow::Result<()>> {
        Box::pin(async move {
            let (user, person) = self.owner(user).await?;
            let arrivals = mails.into_iter().map(|mail| Arrival {
                id: mail.mail,
                thing: Thing { kind: ThingKind::Mail, id: mail.thread.to_string() },
                from: mail.from,
                address: mail.address,
                written_by: mail.written_by,
                title: mail.subject,
                text: mail.text,
                facts: mail.facts,
                // Nobody else ever hears of it, unless its owner wants that.
                audience: Audience::Private,
                at: mail.at,
                is_doubtful: mail.is_doubtful,
                is_seen: mail.is_seen,
                is_news: mail.is_news,
            });
            self.agents.arrived(user, person, &Topic::mail_account(mailbox), arrivals.collect()).await
        })
    }

    fn marked(&self, user: Uuid, mails: Vec<Uuid>, is_read: bool) -> BoxFuture<'_, anyhow::Result<()>> {
        Box::pin(async move {
            let (user, person) = self.owner(user).await?;
            self.agents.marked(user, person, &mails, is_read).await
        })
    }

    fn wants_unread(&self, user: Uuid, mailbox: Uuid, address: String) -> BoxFuture<'_, anyhow::Result<()>> {
        Box::pin(async move {
            // Whoever sends mail chooses the address, and a real one has no room for more than that.
            let is_plain = |c: char| c.is_alphanumeric() || ".-_+@".contains(c);
            if address.len() > LONGEST_ADDRESS || !address.chars().all(is_plain) {
                return Ok(());
            }
            let (user, person) = self.owner(user).await?;
            let question = format!(
                "You marked several emails from {address} as unread again. Do you want the assistant to leave them unread?"
            );
            let instruction = WikiSuggestion {
                applies_to: Topic::mail_account(mailbox).into(),
                text: format!("Leave emails from {address} unread."),
            };
            let ask = Ask { question, instruction: Some(instruction), private: true, ..Ask::default() };
            self.wikis.of(Audience::Private, user, person).await?.ask(&ask).await?;
            Ok(())
        })
    }

    fn forget(&self, user: Uuid, mailbox: Uuid) -> BoxFuture<'_, anyhow::Result<()>> {
        Box::pin(async move {
            let (user, person) = self.owner(user).await?;
            let topic = Topic::mail_account(mailbox);
            self.agents.stop_handling(user, person, &topic).await?;
            Ok(self.wikis.of(Audience::Private, user, person).await?.drop_topic(&topic).await?)
        })
    }
}

/// Lets the AI of the household read what somebody writes for everyone at home, one after the other.
fn tell_the_assistant(agents: Agents) -> Box<dyn Fn(News) + Send + Sync> {
    let (tell, mut told) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Some(news) = told.recv().await {
            if let Err(error) = read_by_the_assistant(&agents, news).await {
                tracing::warn!("The AI could not read what somebody has written: {error:#}");
            }
        }
    });
    Box::new(move |news| {
        // Nobody reads it any more while the hub is being switched off.
        let _ = tell.send(news);
    })
}

async fn read_by_the_assistant(agents: &Agents, news: News) -> anyhow::Result<()> {
    let thing = |id| Thing::new(ThingKind::Post, id);
    match news {
        News::Written(Written { post, is_note, comment, is_back }) => {
            let wrote = |hub_posts::Wrote { id, person, name, text, at }| Wrote { id, person, by: name, text, at };
            let heard = Heard {
                thing: thing(post.id),
                kind: if is_note { "note" } else { "post" },
                topic: Topic::posts(),
                post: wrote(post),
                comment: comment.map(wrote),
                is_back,
            };
            agents.heard(heard).await
        }
        News::Over(id) => agents.is_over(&thing(id)).await,
        News::TakenBack(id) => agents.is_taken_back(&thing(id), id).await,
        News::CommentTakenBack(id) => agents.comment_is_taken_back(id).await,
    }
}

fn person(vault: Vault) -> Box<hub_mail::AskPerson> {
    Box::new(move |user| {
        let vault = vault.clone();
        Box::pin(async move {
            let owner = vault.owners().await?.into_iter().find(|(known, _)| *known == user);
            Ok(owner.context("there is no such account")?.1)
        })
    })
}

/// Everybody who may have handed in something before the hub was started.
async fn readers(databases: &Databases) -> anyhow::Result<Vec<Reader>> {
    let mut readers = Vec::new();
    for (user, person) in databases.vault.owners().await? {
        if databases.private_homes.is_there(user).await? {
            readers.push(Reader { user, person });
        }
    }
    Ok(readers)
}

/// Everybody who can find something: the family, each account, each circle, and each chat that the AI is in.
async fn audiences(databases: &Databases, chat_ai: &ChatAi) -> anyhow::Result<Vec<hub_index::Audience>> {
    use hub_index::Audience::{Home, Own};
    let accounts = databases.vault.owners().await?.into_iter().map(|(user, _)| user);
    let circles = databases.private_homes.circles().all().into_iter().map(|circle| circle.id);
    let own = accounts.chain(circles).chain(chat_ai.memories().await).map(Own);
    Ok(std::iter::once(Home).chain(own).collect())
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
    match databases.vault.claim_link().await {
        Ok(secret) => {
            let link = about.link(secret);
            write_private(&about.setup_link_file, &link.to_string())?;
            Ok(Some(link))
        }
        Err(VaultError::LinkNotValid) => {
            let _ = std::fs::remove_file(&about.setup_link_file);
            Ok(None)
        }
        Err(error) => Err(error.into()),
    }
}

/// Writes a file only the current user can read. On Windows the user's folder already takes care of that.
fn write_private(path: &PathBuf, text: &str) -> io::Result<()> {
    let _ = std::fs::remove_file(path);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    io::Write::write_all(&mut options.open(path)?, text.as_bytes())
}

/// Whoever runs the hub hears when a model needs money or a new key, also when another one has stepped in for it.
async fn tell_about_models(agents: Agents, vault: Vault) {
    let mut troubles = agents.troubles();
    while troubles.changed().await.is_ok() {
        let Some(trouble) = troubles.borrow_and_update().clone() else { continue };
        let provider = trouble.provider.unwrap_or(trouble.model);
        let title = match trouble.why {
            Absence::NoCredit => format!("{provider} is out of credit"),
            _ => format!("{provider} rejected the API key"),
        };
        let text = "To keep the assistant working, allow fallback models in the settings under “AI models”. You can \
                    also enter a new key there or try again.";
        for (user, person) in vault.in_charge().await.unwrap_or_default() {
            if let Err(error) = agents.tell(user, person, &title, text).await {
                tracing::error!("Nobody could be told that a model needs something: {error:#}");
            }
        }
    }
}

/// Checks every hour, because a computer at home is not always on when the day is over.
async fn automatic_restore_points(shared: PrivateHome, private: PrivateHomes, journal: Journal) {
    let mut hours = tokio::time::interval(Duration::from_secs(60 * 60));
    loop {
        hours.tick().await;
        for PrivateHome { home, restore_points } in std::iter::once(shared.clone()).chain(private.opened()) {
            let made = match restore_points.create_if_due(SignedDuration::from_hours(24)).await {
                Ok(Some(_)) => Entry::hub("restore-point", "Created a restore point"),
                Ok(None) => continue,
                Err(error) => {
                    tracing::error!("A daily restore point failed: {error}");
                    Entry::hub("restore-point", "Couldn't create a restore point")
                        .failed("The database reported a problem")
                }
            };
            journal.write_into(&home, made.because("Once a day, if something changed")).await;
        }
    }
}

/// Things to do on the hub's own computer, next to the running server or without it.
pub struct Maintenance {
    databases: Databases,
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
        };
        Ok(Self { databases: Databases::open(config, &data, &secrets, &Live::default()).await?, about })
    }

    /// A link to choose a new password, for someone who forgot theirs.
    pub async fn recover(&self, username: &str) -> anyhow::Result<HubLink> {
        let username = normalize_username(username).map_err(|error| anyhow::anyhow!("the username {error}"))?;
        let (secret, _) = self.databases.vault.recover_link(&username, None).await.map_err(|error| match error {
            VaultError::NotFound => anyhow::anyhow!("there's no account with the username {username}"),
            other => other.into(),
        })?;
        Ok(self.about.link(secret))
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
