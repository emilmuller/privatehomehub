use std::{net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, FromRef, State},
    middleware,
    routing::get,
};
use hub_accounts::Connections;
use hub_agent::Agents;
use hub_apps::Apps;
use hub_atlas::Atlas;
use hub_attachments::Attachments;
use hub_backup::Backups;
use hub_calendar::Calendars;
use hub_changes::History;
use hub_chat_ai::ChatAi;
use hub_connectors::Connectors;
use hub_contacts::Contacts;
use hub_crypto::password::PasswordServer;
use hub_day::Days;
use hub_electricity::ElectricityService;
use hub_features::Features;
use hub_files::Files;
use hub_front::Fronts;
use hub_home::{Home, PrivateHomes, RestorePoints};
use hub_homes::Homes;
use hub_index::Index;
use hub_jobs::Crashes;
use hub_live::Live;
use hub_machine::Machine;
use hub_mail::Mail;
use hub_messages::Messages;
use hub_notice::Notices;
use hub_papers::Papers;
use hub_playing::PlayingService;
use hub_plugins::Plugins;
use hub_posts::Posts;
use hub_protocol::{
    HubInfo, HubKey, HubLink, Me, POSTS, TALK,
    chats::{CALLS, CHATS},
    homes::{ALBUMS, CALENDARS, FILES, Feature, PEOPLE, SCREENS, Software},
    meet::GUESTS,
    prepared,
};
use hub_remote::Remotes;
use hub_rules::Automations;
use hub_screens::Screens;
use hub_search_models::Models;
use hub_skills::Skills;
use hub_sources::Sources;
use hub_tables::Things;
use hub_to_dos::ToDos;
use hub_updates::Updates;
use hub_vault::{SignedInDevice, Vault, VaultError};
use hub_weather::WeatherService;
use hub_web::{ApiError, Area, Gate, add_nonce, remember_who};
use hub_wiki::Wikis;
use tower_http::trace::TraceLayer;
use uuid::Uuid;

use crate::{
    access, addresses,
    approvals::{self, Approvals},
    arrivals::{self, Arrivals},
    auth,
    away::{self, Away},
    children, circles, data, emergency,
    front::Front,
    live, manage, passkeys, place, recovery,
    relay::{self, Relay},
    restore::{self, Restore},
    sign_ins,
    site::Site,
    start_by_itself::{self, StartByItself},
    web_address::{self, AtAddress},
};

/// Everything a request handler can ask for.
#[derive(Clone, FromRef)]
pub struct App {
    pub gate: Gate,
    pub vault: Vault,
    pub home: Home,
    pub private_homes: PrivateHomes,
    pub restore_points: RestorePoints,
    pub files: Files,
    pub backups: Backups,
    pub calendars: Calendars,
    /// The accounts that people have elsewhere, with everything the hub does with them.
    pub connections: Connections,
    pub contacts: Contacts,
    pub attachments: Attachments,
    pub features: Features,
    pub history: History,
    pub screens: Screens,
    pub agents: Agents,
    pub messages: Messages,
    pub chat_ai: ChatAi,
    pub papers: Papers,
    pub to_dos: ToDos,
    pub things: Things,
    pub mail: Mail,
    pub posts: Posts,
    pub notices: Notices,
    pub fronts: Fronts,
    pub days: Days,
    pub sources: Sources,
    pub plugins: Plugins,
    pub playing: PlayingService,
    pub remotes: Remotes,
    pub automations: Automations,
    pub connectors: Connectors,
    pub skills: Skills,
    pub homes: Homes,
    pub away: Away,
    pub relay: Relay,
    pub apps: Apps,
    pub site: Site,
    pub web_address: AtAddress,
    /// Where it answers browsers itself.
    pub front: Front,
    pub live: Live,
    pub map: place::Map,
    pub atlas: Atlas,
    pub index: Index,
    pub search_models: Models,
    pub wikis: Wikis,
    pub weather: WeatherService,
    pub electricity: ElectricityService,
    pub updates: Updates,
    pub machine: Machine,
    /// Only for a hub that can.
    pub start_by_itself: Option<Arc<StartByItself>>,
    pub passwords: Arc<PasswordServer>,
    pub logins: Arc<auth::Logins>,
    pub arrivals: Arc<Arrivals>,
    pub approvals: Arc<Approvals>,
    pub restore: Arc<Restore>,
    pub passkeys: Arc<passkeys::Passkeys>,
    pub about: Arc<About>,
    pub crashes: Crashes,
}

/// Facts about this hub that do not change while it runs.
pub struct About {
    pub key: HubKey,
    /// Addresses that lead here from elsewhere.
    pub configured: Vec<String>,
    pub listen: SocketAddr,
    /// Holds the link to set up the hub until somebody has.
    pub setup_link_file: PathBuf,
    /// Holds the secret for that link if an app has prepared this hub.
    pub setup_secret_file: PathBuf,
    /// See [`crate::Config::any_password_in_browsers`].
    pub any_password_in_browsers: bool,
}

impl About {
    pub fn link(&self, secret: String) -> HubLink {
        HubLink { addresses: self.addresses(), hub_key: self.key, secret, place: None, recovery_code: None }
    }

    /// The secret that an app has prepared this hub with.
    pub fn prepared(&self) -> Option<String> {
        let secret = std::fs::read_to_string(&self.setup_secret_file).ok()?;
        Some(secret.trim().to_owned()).filter(|secret| prepared::is_secret(secret))
    }

    /// The hub has an owner, so nobody needs the link any more.
    pub fn is_set_up(&self) {
        for file in [&self.setup_link_file, &self.setup_secret_file] {
            let _ = std::fs::remove_file(file);
        }
    }

    /// Where apps can try to reach the hub now, best first. It changes with the network of this computer.
    pub fn addresses(&self) -> Vec<String> {
        addresses::addresses(&self.configured, self.listen)
    }
}

impl App {
    pub async fn hub_info(&self) -> Result<HubInfo, ApiError> {
        let hub = self.vault.hub().await?;
        let secret = if hub.claimed { None } else { self.about.prepared() };
        Ok(HubInfo {
            name: hub.name,
            version: hub_release::VERSION.into(),
            claimed: hub.claimed,
            proof: secret.map(|secret| prepared::proof(&secret, &self.about.key)),
        })
    }

    /// See [`sign_ins::devices_changed`].
    pub async fn devices_changed(&self, user: Uuid) -> Result<(), ApiError> {
        Ok(sign_ins::devices_changed(&self.vault, &self.live, user).await?)
    }

    pub async fn me(&self, device: &SignedInDevice) -> Result<Me, ApiError> {
        let person = self.home.person(device.person_id).await?.ok_or(VaultError::NotFound)?;
        Ok(Me {
            user_id: device.user_id,
            username: device.username.clone(),
            role: device.role,
            person,
            device_id: device.device_id,
            hub: self.hub_info().await?,
            addresses: self.about.addresses(),
        })
    }
}

/// The whole web interface. A new feature adds its router here, next to the others.
///
/// Every feature gives its own state to its router, so its handlers are compiled in its own crate. If the state were
/// [`App`], all of them would be compiled again here after every change to any part of the hub, which took minutes.
pub fn router(app: &App) -> Router {
    let gate = &app.gate;
    let own = Router::new()
        .route("/hub", get(hub_info))
        .merge(auth::router())
        .merge(passkeys::router())
        .merge(approvals::router())
        .merge(arrivals::router())
        .merge(manage::router())
        .merge(circles::router())
        .merge(access::router())
        .merge(data::router())
        .merge(emergency::router())
        .merge(children::router())
        .merge(recovery::router())
        .merge(place::router())
        .merge(start_by_itself::router())
        .merge(away::router())
        .merge(web_address::router())
        .merge(relay::router())
        .merge(live::router())
        .merge(restore::router())
        .with_state(app.clone());
    let small_requests = own
        .merge(hub_contacts::router(gate.clone(), app.contacts.clone()))
        .merge(hub_attachments::router(gate.clone(), app.attachments.clone()))
        .merge(hub_features::router(gate.clone(), app.features.clone()))
        .merge(hub_tables::router(gate.clone(), app.home.clone(), app.things.clone()))
        .merge(hub_changes::router(gate.clone(), app.history.clone()))
        .merge(hub_weather::router(
            gate.clone(),
            app.home.clone(),
            app.live.clone(),
            app.vault.clone(),
            app.weather.clone(),
        ))
        .merge(hub_electricity::router(gate.clone(), app.electricity.clone()))
        .merge(hub_atlas::router(gate.clone(), app.atlas.clone()))
        .merge(hub_updates::router(gate.clone(), app.updates.clone()))
        .merge(hub_machine::router(gate.clone(), app.machine.clone()))
        .merge(hub_updates::open_router(app.updates.clone()))
        .merge(hub_papers::router(gate.clone(), app.papers.clone()))
        .merge(hub_to_dos::router(gate.clone(), app.to_dos.clone()))
        .merge(hub_notice::router(gate.clone(), app.notices.clone()))
        .merge(hub_accounts::router(gate.clone(), app.connections.clone()))
        .merge(hub_front::router(gate.clone(), app.fronts.clone()))
        .merge(hub_day::router(gate.clone(), app.days.clone()))
        .merge(hub_sources::router(gate.clone(), app.sources.clone()))
        .merge(hub_homes::router(gate.clone(), app.homes.clone()))
        .merge(hub_backup::router(gate.clone(), app.backups.clone()))
        .merge(hub_apps::router(gate.clone(), app.apps.clone()))
        .merge(hub_index::router(gate.clone(), app.index.clone()))
        .merge(hub_search_models::router(gate.clone(), app.search_models.clone()))
        .merge(hub_wiki::router(gate.clone(), app.wikis.clone(), app.home.clone()))
        .layer(DefaultBodyLimit::max(64 * 1024));
    let features = small_requests
        .merge(hub_files::router(gate.clone(), app.files.clone()))
        .merge(hub_calendar::router(gate.clone(), app.calendars.clone()))
        .merge(hub_agent::router(gate.clone(), app.agents.clone()))
        .merge(hub_screens::router(gate.clone(), app.screens.clone()))
        .merge(hub_plugins::router(gate.clone(), app.plugins.clone()))
        .merge(hub_playing::router(gate.clone(), app.playing.clone()))
        .merge(hub_remote::router(gate.clone(), app.remotes.clone()))
        .merge(hub_rules::router(gate.clone(), app.automations.clone()))
        .merge(hub_connectors::router(gate.clone(), app.connectors.clone()))
        .merge(hub_skills::router(gate.clone(), app.skills.clone(), app.wikis.clone(), app.home.clone()))
        .merge(hub_messages::router(gate.clone(), app.messages.clone()))
        .merge(hub_posts::router(gate.clone(), app.posts.clone()))
        .merge(hub_chat_ai::router(gate.clone(), app.chat_ai.clone()))
        .merge(hub_mail::router(gate.clone(), app.mail.clone()));
    Router::new()
        .nest("/v1", features)
        .fallback(async || ApiError::not_found())
        .layer(middleware::from_fn_with_state(app.gate.clone(), remember_who))
        .layer(middleware::from_fn_with_state(app.gate.clone(), add_nonce))
        .layer(TraceLayer::new_for_http())
}

/// What apps that somebody else made can be allowed to use. A feature that opens something for them adds its area here
/// and its routes below.
pub const AREAS: &[Area] = &[hub_calendar::AREA, hub_files::AREA, hub_agent::AREA];

/// What the hub has for apps that somebody else made and for browsers, behind a door of its own. `everything` is the router
/// above, which only a page gets to on which somebody has signed in.
pub fn outside(app: &App, everything: Router) -> Router {
    let gate = &app.gate;
    let features = Router::new()
        .merge(hub_calendar::outside_router(gate.clone(), app.calendars.clone()))
        .merge(hub_files::outside_router(gate.clone(), app.files.clone()))
        .merge(hub_agent::outside_router(gate.clone(), app.agents.clone()))
        .layer(middleware::from_fn_with_state(gate.clone(), remember_who))
        .merge(app.messages.for_guests())
        .merge(hub_links::router(app.homes.clone(), for_links(app)))
        .merge(app.web_address.for_everybody())
        .merge(app.site.router(app, everything));
    hub_apps::outside(&app.apps, features).layer(TraceLayer::new_for_http())
}

/// The web interface for hubs of other homes, and what they hear about this one. They come in over a connection of their
/// own, and only those that are connected. Handlers take `FromHome` and ask `Homes::may` what that home may see.
///
/// Whoever adds something that homes can do with each other adds its routes and its [`Feature`] here. What others have to
/// know about that is in `docs/between-homes.md`.
pub fn between_homes(app: &App) -> (Router, hub_homes::About) {
    let homes = &app.homes;
    let known = [
        (vec![PEOPLE, TALK], Router::new()),
        (vec![CHATS, CALLS, GUESTS], hub_messages::between_homes(homes.clone(), app.messages.clone())),
        (vec![ALBUMS, FILES], hub_files::between_homes(app.files.clone(), homes.clone())),
        (vec![POSTS], hub_posts::between_homes(app.posts.clone(), homes.clone())),
        (vec![CALENDARS], hub_calendar::between_homes(app.calendars.clone(), homes.clone())),
        (vec![SCREENS], hub_screens::between_homes(homes.clone(), app.screens.clone())),
    ];
    let (mut routes, mut features) = (Router::new(), Vec::new());
    for (names, its) in known {
        routes = routes.merge(its);
        features.extend(names.into_iter().map(Feature::known));
    }
    let software = Software {
        name: "Private Home Hub".into(),
        version: hub_release::VERSION.into(),
        source: Some(hub_release::RELEASES.into()),
    };
    let remember = middleware::from_fn_with_state(app.gate.clone(), remember_who);
    let router = hub_homes::between_homes(homes.clone(), routes.layer(remember));
    (router.layer(TraceLayer::new_for_http()), hub_homes::About { software: Some(software), features })
}

/// What somebody can see who opens a link in a browser, for every kind of thing that
/// [`opens_in_browsers`](hub_homes::Shareable::opens_in_browsers). The page of [`hub_links`] has to know how to show it.
fn for_links(app: &App) -> Router {
    Router::new().merge(hub_files::for_links(app.files.clone(), app.homes.clone()))
}

async fn hub_info(State(app): State<App>) -> Result<Json<HubInfo>, ApiError> {
    app.hub_info().await.map(Json)
}

/// How long a sign-in may take between its two steps.
pub const LOGIN_TIMEOUT: Duration = Duration::from_secs(120);
