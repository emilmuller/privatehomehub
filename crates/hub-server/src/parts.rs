//! Puts the parts of a hub together. A new feature opens here, and goes into [`App`] for everything that handles
//! requests. What it does by itself begins in `work.rs`.

use std::{
    net::SocketAddr,
    path::Path,
    sync::{Arc, OnceLock},
};

use anyhow::Context;
use hub_accounts::{Accounts, Connections, PartOfHub};
use hub_agent::Agents;
use hub_apps::{Apps, Door};
use hub_atlas::Atlas;
use hub_attachments::Attachments;
use hub_backup::Backups;
use hub_calendar::{Calendars, Linked};
use hub_certificates::LETS_ENCRYPT;
use hub_changes::{Deleted, Elsewhere, History, Trash};
use hub_chat_ai::ChatAi;
use hub_connectors::Connectors;
use hub_contacts::{Contacts, Ties};
use hub_day::Days;
use hub_electricity::ElectricityService;
use hub_entrance::{Entrance, Kept};
use hub_features::Features;
use hub_files::{Files, SharedAlbums, SharedFiles};
use hub_front::Fronts;
use hub_home::{Asking, Journal};
use hub_homes::Homes;
use hub_index::Index;
use hub_internet::Internet;
use hub_jobs::Crashes;
use hub_keeper::Update;
use hub_libraries::Libraries;
use hub_live::{Live, To};
use hub_logos::Logos;
use hub_machine::Machine;
use hub_mail::Mail;
use hub_messages::Messages;
use hub_notice::Notices;
use hub_papers::Papers;
use hub_playing::PlayingService;
use hub_plugins::{Plugins, Services, SmartHome};
use hub_posts::Posts;
use hub_protocol::{Era, POSTS};
use hub_remote::Remotes;
use hub_rules::Automations;
use hub_safe::Safe;
use hub_screens::{Screens, Things};
use hub_search_models::Models;
use hub_skills::Skills;
use hub_source_code::Source;
use hub_sources::Sources;
use hub_tls::HubIdentity;
use hub_to_dos::ToDos;
use hub_updates::Updates;
use hub_vault::Vault;
use hub_weather::{NightSky, WeatherService};
use hub_web::Gate;
use hub_web_address::{AtHome, WebAddress};
use hub_wiki::{SharedPages, Wikis};
use rustls::ServerConfig;
use uuid::Uuid;

use crate::{
    across::ThroughContacts,
    app::{self, About, App},
    away::Away,
    children,
    config::Config,
    databases::Databases,
    diary::{HomeDiary, PhotoJudge},
    emergency,
    front::Front,
    jobs::CrashNotices,
    manage, nearby, passkeys, place, programs, recovery,
    relay::Relay,
    restore::Restore,
    secrets::Secrets,
    set_up, sign_ins, silent,
    site::Site,
    space,
    start_by_itself::StartByItself,
    web_address::{self, AtAddress},
    wiki_data,
    with_ai::{self, MailHandler, has_ai},
    workroom,
};

/// How far the UDP port for devices that are not at home is from the port for those that are. The one next to that
/// belongs to other homes.
const AWAY_PORT: u16 = 10;

/// What all parts stand on.
pub struct Ground<'a> {
    pub config: &'a Config,
    pub data: &'a Path,
    pub secrets: &'a Secrets,
    pub identity: &'a HubIdentity,
    pub databases: &'a Databases,
    pub live: &'a Live,
    pub journal: &'a Journal,
    pub tls: &'a Arc<ServerConfig>,
    /// Where apps that somebody else made come in.
    pub apps_address: SocketAddr,
    /// `None` if they are not installed, such as while somebody develops them.
    pub programs: &'a Option<Update>,
}

impl App {
    /// Opens all parts. Nothing works by itself yet, and nobody is let in.
    pub async fn open(ground: &Ground<'_>, about: Arc<About>) -> anyhow::Result<Self> {
        let Ground { config, data, secrets, identity, databases, live, journal, .. } = *ground;
        let address = WebAddress::default();
        let at_home = AtHome::new(nearby::names(about.key));
        let door = Door::new(address.clone(), &config.apps_addresses, ground.apps_address, at_home.clone())?;
        let entrance = Entrance::new(Kept::open(secrets.web()), at_home.names().to_vec());
        let front = Front::new(config.web_listen, entrance, at_home);
        let era = hub_backup::era(data)?;
        let relay = Relay::open(config, databases.vault.clone(), live.clone(), secrets.relay()?).await?;
        let homes = ground.homes(about.listen.port(), &relay, address.clone()).await?;
        // What earlier versions kept outside of PostgreSQL to search in.
        let _ = tokio::fs::remove_dir_all(data.join("index")).await;
        let index = Index::new();
        let attachments = databases.attachments.clone();
        let attachments = Attachments::open(attachments, index.clone(), databases.home.clone(), live.clone()).await?;
        let ties = Ties::open(databases.contacts.clone()).await?;
        // What belongs to events, wherever they are.
        let linked = Linked { ties: ties.clone(), attachments: attachments.clone() };
        let only_public = !config.allow_local_web;
        let internet = Internet::new(only_public)?;
        let logos = match &config.logo_service {
            Some(address) => Logos::pretend(Internet::new(false)?, address),
            None => Logos::new(internet.clone()),
        };
        let contacts = Contacts::new(hub_contacts::Setup {
            family: databases.home.clone(),
            private: databases.private_homes.clone(),
            ties,
            homes: homes.clone(),
            logos: logos.clone(),
            internet: internet.clone(),
            live: live.clone(),
            journal: journal.clone(),
        });
        let files = ground.files(&era, &homes, &contacts, &index).await?;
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
        let search_models = Models::open(hub_search_models::Setup {
            file: secrets.search_settings(),
            folder: config.models(data),
            runs_models: !config.no_search_model,
            safe: safe.clone(),
            index: index.clone(),
        })?;
        let register = config.device_register.clone();
        let register = register.map_or_else(|| hub_firmware::REGISTER.parse(), Ok)?;
        let other_address = |service: &String| {
            let (host, address) = service.split_once('=').context("A plugin service needs the form host=address")?;
            anyhow::Ok((host.to_owned(), address.parse()?))
        };
        let instead = config.plugin_services.iter().map(other_address).collect::<Result<_, _>>()?;
        let plugins = Plugins::open(
            databases.plugins.clone(),
            safe.clone(),
            databases.home.clone(),
            live.clone(),
            journal.clone(),
            SmartHome { folder: data.join("smart-home"), register },
            Services { only_public, instead },
        )
        .await?;
        let electricity = ElectricityService::open(
            data.join("electricity"),
            config.electricity_service.as_deref().map(hub_electricity::Services::all_at).unwrap_or_default(),
            databases.home.clone(),
            plugins.clone(),
            live.clone(),
            journal.clone(),
        )?;
        let automations = Automations::new(
            (databases.home.clone(), databases.private_homes.clone()),
            databases.vault.clone(),
            plugins.clone(),
            live.clone(),
            reqwest::Client::new(),
            data.join("libraries"),
        );
        let playing = PlayingService::new(files.clone(), plugins.clone(), live.clone());
        let remotes =
            Remotes::open(data.join("remotes"), secrets.phones()?, plugins.clone(), live.clone(), journal.clone())?;
        let connectors = ground.connectors(&safe)?;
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
        // Only one, because somebody may be signing in to one of them.
        let accounts = Accounts::new(safe.clone(), internet.clone(), config.sign_in_service.clone());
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
        let crashes = Crashes::new(live.clone());
        let agents = Agents::new(hub_agent::Setup {
            settings_file: secrets.ai_settings(),
            era: era.clone(),
            safe: safe.clone(),
            accounts: accounts.clone(),
            home: databases.home.clone(),
            restore_points: databases.restore_points.clone(),
            databases: databases.accounts.clone(),
            private_homes: databases.private_homes.clone(),
            live: live.clone(),
            journal: journal.clone(),
            only_public_web: only_public,
            pretend_web: config.pretend_web,
            browser_folder: data.join("browser"),
            calendar_providers: calendar_providers.clone(),
            linked: linked.clone(),
            files: files.clone(),
            atlas: atlas.clone(),
            has_mail: {
                let accounts = accounts.clone();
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
            owners: {
                let vault = databases.vault.clone();
                Box::new(move || {
                    let vault = vault.clone();
                    Box::pin(async move { Ok(vault.owners().await?) })
                })
            },
            people: {
                let (home, vault) = (databases.home.clone(), databases.vault.clone());
                Box::new(move || {
                    let (home, vault) = (home.clone(), vault.clone());
                    Box::pin(async move { manage::everybody(&home, &vault).await })
                })
            },
            carers: Arc::new(children::ByVault(databases.vault.clone())),
            plugins: plugins.clone(),
            automations: automations.clone(),
            connectors: connectors.clone(),
            homes: homes.clone(),
            screens: screens.clone(),
            libraries: libraries.clone(),
            workroom: workroom::OnTheHub::open(data.join("workroom")),
            index: index.clone(),
            source_code: source_code(),
            wikis: wikis.clone(),
            to_dos: to_dos.clone(),
            notices: notices.clone(),
            crashes: crashes.clone(),
        })?;
        files.set_diary(Arc::new(HomeDiary {
            home: databases.home.clone(),
            private_homes: databases.private_homes.clone(),
            vault: databases.vault.clone(),
            providers: calendar_providers.clone(),
            linked: linked.clone(),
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
            config.for_guests(address.clone()),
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
        let backups = Backups::open(
            data.to_owned(),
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
            (calendar_providers, linked),
            accounts.clone(),
            live.clone(),
            journal.clone(),
        );
        let papers = Papers::new(
            databases.home.clone(),
            databases.private_homes.clone(),
            files.clone(),
            calendars.clone(),
            to_dos.clone(),
            attachments.clone(),
            contacts.clone(),
            with_ai::letter_reader(agents.clone()),
        );
        let mail = Mail::new(hub_mail::Setup {
            era,
            databases: databases.accounts.clone(),
            accounts: accounts.clone(),
            internet: internet.clone(),
            logos: logos.clone(),
            home: databases.home.clone(),
            files: files.clone(),
            papers: papers.clone(),
            calendars: calendars.clone(),
            index: index.clone(),
            live: live.clone(),
            journal: journal.clone(),
            contacts: contacts.clone(),
            to_dos: to_dos.clone(),
            has_ai: has_ai(&agents),
            sorter: with_ai::mail_reader(agents.clone(), databases.vault.clone(), true),
            writer: with_ai::mail_reader(agents.clone(), databases.vault.clone(), false),
            tasks: with_ai::tasks(agents.clone(), databases.vault.clone()),
            person: with_ai::person(databases.vault.clone()),
            handler: Box::new(MailHandler {
                agents: agents.clone(),
                vault: databases.vault.clone(),
                wikis: wikis.clone(),
            }),
            pretend: config.mail_service.clone(),
        })?;
        let _ = mail_there.set(mail.clone());
        let posts = ground.posts(&homes, &files, &index, &agents).await?;
        let updates = ground.updates(&messages)?;
        let days = Days::new(hub_day::Setup {
            home: databases.home.clone(),
            private_homes: databases.private_homes.clone(),
            vault: databases.vault.clone(),
            calendars: calendars.clone(),
            weather: weather.clone(),
            notices: notices.clone(),
            live: live.clone(),
            has_ai: has_ai(&agents),
            ask: with_ai::day_reader(agents.clone()),
        });
        let parts: Vec<Arc<dyn PartOfHub>> =
            vec![Arc::new(mail.clone()), Arc::new(calendars.clone()), Arc::new(agents.clone())];
        let connections = Connections::new(accounts.clone(), parts, live.clone());
        screens.keep_personal_in(agents.personal());
        let fronts = ground.fronts(&agents, &screens);
        let features = ground.features(&internet, &homes, &updates, &agents)?;
        let sources = Sources::open(databases.sources.clone(), safe, files.clone(), live.clone()).await?;
        let away = Away::new(
            secrets.away()?,
            config.how_far(about.listen.port().checked_add(AWAY_PORT).unwrap_or_default(), relay.chosen()),
            ground.tls.clone(),
            databases.vault.clone(),
            live.clone(),
        );
        // Before anybody begins to work for them.
        let there = databases.vault.owners().await?;
        for (user, person) in databases.vault.owners_of_removed().await? {
            // In case the hub was switched off between the two.
            if there.iter().all(|(_, one)| *one != person) {
                databases.private_homes.circles().account_removed(person, user).await?;
            }
            accounts.set_resting(user, true);
            connectors.set_resting(user, true);
            sources.set_resting(user, true);
        }

        let this = Self {
            gate: Gate::new(databases.vault.clone()),
            vault: databases.vault.clone(),
            home: databases.home.clone(),
            private_homes: databases.private_homes.clone(),
            restore_points: databases.restore_points.clone(),
            history: History::new(
                databases.home.clone(),
                databases.private_homes.clone(),
                vec![
                    Arc::new(agents.clone()),
                    Arc::new(mail.clone()),
                    Arc::new(files.clone()),
                    Arc::new(attachments.clone()),
                    Arc::new(hub_wiki::Edited {
                        wikis: wikis.clone(),
                        family: databases.home.clone(),
                        vault: databases.vault.clone(),
                    }),
                    deleted(agents.clone(), databases),
                    deleted(posts.clone(), databases),
                    deleted(files.clone(), databases),
                    deleted(mail.clone(), databases),
                    deleted(wikis.clone(), databases),
                ],
                homes.clone(),
            ),
            attachments,
            things: hub_tables::Things::new(databases.home.clone(), databases.private_homes.clone()),
            skills: Skills::new(internet, connectors.clone())?,
            apps: Apps::new(databases.vault.clone(), door, app::AREAS.to_vec(), only_public)?,
            map: place::Map::new(journal.clone())?,
            start_by_itself: StartByItself::of(config)?.map(Arc::new),
            passwords: Arc::new(secrets.passwords(identity)?),
            passkeys: Arc::new(passkeys::Passkeys::new(&identity.key())?),
            restore: Arc::new(Restore::new(data.to_owned(), config.postgres_programs.clone())),
            crashes,
            logins: Arc::default(),
            arrivals: Arc::default(),
            approvals: Arc::default(),
            web_address: AtAddress::new(web_address::Setup {
                address,
                vault: databases.vault.clone(),
                live: live.clone(),
                program: config
                    .funnel
                    .clone()
                    .or_else(|| hub_keeper::beside(&hub_keeper::file_name(hub_keeper::FUNNEL))),
                folder: data.join("tailscale"),
                listens_at: ground.apps_address,
                given: config.apps_addresses.first().map(|address| address.trim_end_matches('/').to_owned()),
                front: front.clone(),
                certificates_from: config.certificates_from.clone().unwrap_or_else(|| LETS_ENCRYPT.into()),
                away: away.clone(),
            })?,
            site: Site::new(
                config.site.clone().or_else(|| hub_keeper::beside(hub_keeper::SITE)),
                ground.tls.clone(),
                databases.vault.clone(),
                live.clone(),
                front.clone(),
            ),
            front,
            live: live.clone(),
            files,
            backups,
            calendars,
            connections,
            contacts,
            features,
            screens,
            agents,
            messages,
            chat_ai,
            papers,
            to_dos,
            mail,
            posts,
            notices,
            fronts,
            days,
            sources,
            connectors,
            plugins,
            playing,
            remotes,
            automations,
            homes,
            away,
            relay,
            atlas,
            index,
            search_models,
            wikis,
            weather,
            electricity,
            updates,
            machine: {
                let database = data.join("postgres");
                let keeper = ground.programs.as_ref().map(|update| update.folder().to_owned());
                Machine::new(data, keeper, move || hub_postgres::process_in(&database))
            },
            about,
        };
        this.introduce();
        Ok(this)
    }

    /// Lets connected homes in, and offers them what people here can share with them.
    pub fn open_to_homes(&self, config: &Config) {
        let (routes, about) = app::between_homes(self);
        let (routes, about) = match config.between_homes {
            Some(change) => change(routes, about),
            None => (routes, about),
        };
        self.homes.opens(routes, about);
        self.homes.offers(vec![
            Arc::new(self.calendars.clone()),
            Arc::new(SharedAlbums(self.files.clone())),
            Arc::new(SharedFiles(self.files.clone())),
            Arc::new(self.screens.clone()),
            Arc::new(self.contacts.clone()),
            Arc::new(Things(self.screens.clone())),
            Arc::new(self.automations.clone()),
            Arc::new(SharedPages { wikis: self.wikis.clone(), home: self.home.clone() }),
        ]);
    }

    /// Tells the parts that show something from everywhere who has something for them.
    fn introduce(&self) {
        let Self { notices, fronts, index, wikis, vault, .. } = self;
        notices.add(self.connections.clone());
        notices.add(self.days.clone());
        notices.add(self.screens.clone());
        notices.add(self.papers.clone());
        notices.add(self.mail.clone());
        notices.add(wikis.clone());
        notices.add(self.plugins.clone());
        notices.add(self.weather.clone());
        notices.add(self.relay.clone());
        notices.add(self.web_address.clone());
        notices.add(space::DiskSpace::new(vault.clone(), self.backups.clone()));
        notices.add(silent::SilentDevices::new(vault.clone(), self.plugins.clone()));
        notices.add(set_up::SetUp { home: self.home.clone(), vault: vault.clone() });
        notices.add(sign_ins::SignIns { vault: vault.clone(), logins: self.logins.clone(), live: self.live.clone() });
        notices.add(emergency::EmergencyRequests { vault: vault.clone(), home: self.home.clone() });
        notices.add(self.permissions());
        let circles = self.private_homes.circles().clone();
        notices.add(recovery::Recoveries { vault: vault.clone(), home: self.home.clone(), circles });
        notices.add(hub_backup::Watch { backups: self.backups.clone(), vault: vault.clone() });
        notices.add(CrashNotices { crashes: self.crashes.clone(), vault: vault.clone() });
        notices.add(self.features.clone());

        fronts.add(self.days.clone());
        fronts.add(notices.clone());
        fronts.add(self.weather.clone());
        fronts.add(self.plugins.clone());
        fronts.add(self.electricity.clone());
        fronts.add(self.screens.clone());
        fronts.add(self.files.clone());
        fronts.add(self.posts.clone());

        wikis.add_topics(Arc::new(self.mail.clone()));
        wikis.add_topics(Arc::new(self.posts.clone()));
        wikis.add_topics(Arc::new(self.agents.clone()));
        wikis.show_data(Arc::new(wiki_data::OnPages(self.screens.clone())));

        index.add(Arc::new(self.files.clone()));
        index.add(Arc::new(self.posts.clone()));
        index.add(Arc::new(self.attachments.clone()));
        // Last, because it leaves out what the others tell about.
        index.add(Arc::new(self.mail.clone()));
        let across = Arc::new(ThroughContacts(self.contacts.clone()));
        index.add_homes(self.home.clone(), self.private_homes.clone(), across);
    }
}

impl Ground<'_> {
    async fn homes(&self, port: u16, relay: &Relay, address: WebAddress) -> anyhow::Result<Homes> {
        let databases = self.databases;
        let homes = Homes::open(
            databases.homes.clone(),
            databases.vault.clone(),
            (databases.home.clone(), databases.private_homes.circles().clone(), self.journal.clone()),
            self.live.clone(),
            self.secrets.identity()?,
            self.secrets.bridge()?,
            self.config.how_far(port, relay.chosen()),
            address,
        );
        Ok(homes.await?)
    }

    async fn files(&self, era: &Era, homes: &Homes, contacts: &Contacts, index: &Index) -> anyhow::Result<Files> {
        let Self { config, data, databases, .. } = self;
        let store = hub_backup::open_store(data).await?;
        let from_others = hub_blobs::Folder { path: data.join("cache/from-other-homes") };
        let from_others = hub_blobs::PlaceConfig::Folder(from_others);
        let from_others = hub_blobs::Store::open(&from_others, data.join("uploads")).await?;
        let files = Files::open(
            databases.files.clone(),
            databases.vault.clone(),
            store,
            from_others,
            self.secrets.files_key()?,
            databases.home.clone(),
            homes.clone(),
            databases.private_homes.clone(),
            contacts.clone(),
            databases.restore_points.clone(),
            hub_files::Models {
                folder: config.models(data),
                search: !config.no_photo_search,
                read: !config.no_photo_reading,
                hear: !config.no_transcription,
            },
            index.clone(),
            self.live.clone(),
            self.journal.clone(),
            era.id,
        );
        Ok(files.await?)
    }

    fn connectors(&self, safe: &Safe) -> anyhow::Result<Connectors> {
        let circles = self.databases.private_homes.circles().clone();
        Ok(Connectors::open(hub_connectors::Setup {
            safe: safe.clone(),
            is_in: Arc::new(move |circle, person| circles.for_person(circle, person).is_some()),
            live: self.live.clone(),
            folder: self.data.join("connectors"),
            only_public: !self.config.allow_local_web,
            page: Some(hub_connectors::PAGE.into()),
            registry: hub_connectors::REGISTRY.into(),
        })?)
    }

    async fn posts(&self, homes: &Homes, files: &Files, index: &Index, agents: &Agents) -> anyhow::Result<Posts> {
        let databases = self.databases;
        let posts = Posts::open(hub_posts::Setup {
            pool: databases.posts.clone(),
            home: databases.home.clone(),
            private_homes: databases.private_homes.clone(),
            homes: homes.clone(),
            files: files.clone(),
            index: index.clone(),
            live: self.live.clone(),
            is_read: with_ai::reads_along(agents),
            ask: with_ai::note_reader(agents.clone(), databases.vault.clone()),
            tell: with_ai::tell_the_assistant(agents.clone()),
        });
        Ok(posts.await?)
    }

    fn updates(&self, messages: &Messages) -> anyhow::Result<Updates> {
        let calls = messages.clone();
        Ok(Updates::open(hub_updates::Setup {
            source: self.config.updates_from()?,
            programs: self.programs.clone().filter(|_| self.config.kept),
            data: self.data.to_owned(),
            left_out: programs::LEFT_OUT,
            home: self.databases.home.clone(),
            journal: self.journal.clone(),
            live: self.live.clone(),
            is_busy: Box::new(move || {
                let calls = calls.clone();
                Box::pin(async move { calls.has_calls().await })
            }),
            room: |folder| hub_backup::free(folder).ok().flatten(),
        })?)
    }

    fn fronts(&self, agents: &Agents, screens: &Screens) -> Fronts {
        let screens = screens.clone();
        Fronts::new(hub_front::Setup {
            vault: self.databases.vault.clone(),
            private_homes: self.databases.private_homes.clone(),
            live: self.live.clone(),
            has_ai: has_ai(agents),
            ask: with_ai::home_arranger(agents.clone()),
            left_out: Box::new(move |user, person| {
                let screens = screens.clone();
                Box::pin(async move { screens.left_out(user, person).await.map_err(|error| error.to_string()) })
            }),
        })
    }

    fn features(
        &self,
        internet: &Internet,
        homes: &Homes,
        updates: &Updates,
        agents: &Agents,
    ) -> anyhow::Result<Features> {
        let (homes, vault) = (homes.clone(), self.databases.vault.clone());
        Ok(Features::new(hub_features::Setup {
            home: self.databases.home.clone(),
            private: self.databases.private_homes.clone(),
            internet: internet.clone(),
            journal: self.journal.clone(),
            repository: match self.config.updates_from()? {
                hub_release::Source::GitHub(project) => {
                    Some(hub_features::Repository::new(project, self.config.issue_service.as_deref()))
                }
                _ => None,
            },
            version: this_version(updates),
            friends: Box::new(move || homes.connected().into_iter().map(|home| home.name).collect()),
            accounts: Box::new(move || {
                let vault = vault.clone();
                Box::pin(async move { by_charge(&vault).await })
            }),
            ask: with_ai::request_reader(agents.clone()),
        }))
    }
}

/// How the hub and the app work, in exactly this version.
fn source_code() -> Source {
    static PACKED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/source-code.zst"));
    match PACKED {
        // See `build.rs`.
        [] => Source::Folder(concat!(env!("CARGO_MANIFEST_DIR"), "/../..").into()),
        packed => Source::Packed(packed),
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

/// Shows what people deleted there in Activity.
fn deleted(trash: impl Trash, databases: &Databases) -> Arc<dyn Elsewhere> {
    let circles = databases.private_homes.circles().clone();
    Arc::new(Deleted { trash, family: databases.home.clone(), circles })
}
