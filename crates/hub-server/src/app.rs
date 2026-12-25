use std::{net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, FromRef, State},
    middleware,
    routing::get,
};
use hub_agent::Agents;
use hub_apps::Apps;
use hub_atlas::Atlas;
use hub_backup::Backups;
use hub_calendar::Calendars;
use hub_changes::History;
use hub_chat_ai::ChatAi;
use hub_contacts::Contacts;
use hub_crypto::password::PasswordServer;
use hub_day::Days;
use hub_facts::Facts;
use hub_files::Files;
use hub_front::Fronts;
use hub_home::{Home, PrivateHomes, RestorePoints};
use hub_homes::Homes;
use hub_index::Index;
use hub_live::{Live, To};
use hub_look::Looks;
use hub_mail::Mail;
use hub_messages::Messages;
use hub_notice::Notices;
use hub_papers::Papers;
use hub_plugins::Plugins;
use hub_posts::Posts;
use hub_protocol::{HubInfo, HubKey, HubLink, Me};
use hub_screens::Screens;
use hub_search_models::Models;
use hub_sources::Sources;
use hub_updates::Updates;
use hub_vault::{DEVICES, SignedInDevice, Vault};
use hub_weather::WeatherService;
use hub_web::{ApiError, Area, Gate, add_nonce, remember_who};
use hub_wiki::Wikis;
use tower_http::trace::TraceLayer;
use uuid::Uuid;

use crate::{
    addresses,
    arrivals::{self, Arrivals},
    auth,
    away::{self, Away},
    circles, emergency, live, manage, passkeys, place,
    restore::{self, Restore},
    start_by_itself::{self, StartByItself},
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
    pub contacts: Contacts,
    pub facts: Facts,
    pub history: History,
    pub screens: Screens,
    pub agents: Agents,
    pub messages: Messages,
    pub chat_ai: ChatAi,
    pub papers: Papers,
    pub mail: Mail,
    pub posts: Posts,
    pub notices: Notices,
    pub looks: Looks,
    pub fronts: Fronts,
    pub days: Days,
    pub sources: Sources,
    pub plugins: Plugins,
    pub homes: Homes,
    pub away: Away,
    pub apps: Apps,
    pub live: Live,
    pub map: place::Map,
    pub atlas: Atlas,
    pub index: Index,
    pub search_models: Models,
    pub wikis: Wikis,
    pub weather: WeatherService,
    pub updates: Updates,
    /// Only for a hub that can.
    pub start_by_itself: Option<Arc<StartByItself>>,
    pub passwords: Arc<PasswordServer>,
    pub logins: Arc<auth::Logins>,
    pub arrivals: Arc<Arrivals>,
    pub restore: Arc<Restore>,
    pub passkeys: Arc<passkeys::Passkeys>,
    pub about: Arc<About>,
}

/// Facts about this hub that do not change while it runs.
pub struct About {
    pub key: HubKey,
    /// Addresses that lead here from elsewhere.
    pub configured: Vec<String>,
    pub listen: SocketAddr,
    /// Holds the link to set up the hub until somebody has.
    pub setup_link_file: PathBuf,
}

impl About {
    pub fn link(&self, secret: String) -> HubLink {
        HubLink { addresses: self.addresses(), hub_key: self.key, secret, place: None }
    }

    /// Where apps can try to reach the hub now, best first. It changes with the network of this computer.
    pub fn addresses(&self) -> Vec<String> {
        addresses::addresses(&self.configured, self.listen)
    }
}

impl App {
    pub async fn hub_info(&self) -> Result<HubInfo, ApiError> {
        let hub = self.vault.hub().await?;
        Ok(HubInfo { name: hub.name, version: hub_release::VERSION.into(), claimed: hub.claimed })
    }

    /// Said after a device of this account was signed in or out. The parents of a child see its devices as well.
    pub async fn devices_changed(&self, user: Uuid) -> Result<(), ApiError> {
        for user in self.vault.who_sees_devices_of(user).await? {
            self.live.tell(To::User(user), DEVICES);
        }
        Ok(())
    }

    pub async fn me(&self, device: &SignedInDevice) -> Result<Me, ApiError> {
        let person = match self.home.person(device.person_id).await? {
            Some(person) => person,
            // The home database can go back to a time before this person was added. The account still counts.
            None => self.home.ensure_person(device.person_id, &device.username).await?,
        };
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
pub fn router(app: App) -> Router {
    let small_requests = Router::new()
        .route("/hub", get(hub_info))
        .merge(auth::router())
        .merge(passkeys::router())
        .merge(arrivals::router())
        .merge(manage::router())
        .merge(circles::router())
        .merge(emergency::router())
        .merge(hub_contacts::router())
        .merge(hub_facts::router())
        .merge(hub_changes::router())
        .merge(place::router())
        .merge(hub_weather::router())
        .merge(hub_atlas::router())
        .merge(start_by_itself::router())
        .merge(hub_updates::router())
        .merge(hub_updates::open_router())
        .merge(away::router())
        .merge(live::router())
        .merge(hub_papers::router())
        .merge(hub_notice::router())
        .merge(hub_look::router())
        .merge(hub_front::router())
        .merge(hub_day::router())
        .merge(hub_sources::router())
        .merge(hub_homes::router())
        .merge(hub_backup::router())
        .merge(restore::router())
        .merge(hub_apps::router())
        .merge(hub_index::router())
        .merge(hub_search_models::router())
        .merge(hub_wiki::router())
        .layer(DefaultBodyLimit::max(64 * 1024));
    Router::new()
        .nest(
            "/v1",
            small_requests
                .merge(hub_files::router())
                .merge(hub_calendar::router())
                .merge(hub_agent::router())
                .merge(hub_screens::router())
                .merge(hub_plugins::router())
                .merge(hub_messages::router())
                .merge(hub_posts::router())
                .merge(hub_chat_ai::router())
                .merge(hub_mail::router()),
        )
        .fallback(async || ApiError::not_found())
        .layer(middleware::from_fn(remember_who))
        .layer(middleware::from_fn_with_state(app.gate.clone(), add_nonce))
        .layer(TraceLayer::new_for_http())
        .with_state(app)
}

/// What apps that somebody else made can be allowed to use. A feature that opens something for them adds its area here
/// and its routes below.
pub const AREAS: &[Area] = &[hub_calendar::AREA, hub_files::AREA, hub_agent::AREA];

/// The web interface for apps that somebody else made, behind a door of its own. None of the routes above are there.
pub fn outside(app: App) -> Router {
    let features = Router::new()
        .merge(hub_calendar::outside_router())
        .merge(hub_files::outside_router())
        .merge(hub_agent::outside_router())
        .layer(middleware::from_fn(remember_who));
    hub_apps::outside(&app.apps, features).layer(TraceLayer::new_for_http()).with_state(app)
}

/// The web interface for hubs of other homes. They come in over a connection of their own, and only those that are
/// connected. Handlers take `FromHome` and ask `Homes::may` what that home may see.
pub fn between_homes(app: App) -> Router {
    let features = Router::new()
        .merge(hub_messages::between_homes())
        .merge(hub_files::between_homes())
        .merge(hub_posts::between_homes())
        .merge(hub_calendar::between_homes())
        .merge(hub_screens::between_homes())
        .layer(middleware::from_fn(remember_who));
    hub_homes::between_homes(features).layer(TraceLayer::new_for_http()).with_state(app)
}

async fn hub_info(State(app): State<App>) -> Result<Json<HubInfo>, ApiError> {
    app.hub_info().await.map(Json)
}

/// How long a sign-in may take between its two steps.
pub const LOGIN_TIMEOUT: Duration = Duration::from_secs(120);
