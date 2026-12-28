//! Lets people use the hub from apps that somebody else made: a calendar program, a file manager, another AI.
//!
//! Those apps come in through a door of their own, a second address of the hub, because they cannot check the hub's
//! identity the way our own apps do. Behind it are only the routes that features open on purpose. Each app works for
//! one person and gets no more than that person allowed.
//!
//! There are two ways in:
//!
//! - **A password for one app**, for programs that ask for a username and a password. See [`routes`].
//! - **OAuth 2.1**, for apps that can ask by themselves, as the Model Context Protocol wants it: the app is known by
//!   the address of its description (Client ID Metadata Documents), and a person lets it in with a code. They do that
//!   in our own app, so the page that an app opens never asks for the password of the hub. See [`authorize`] and
//!   [`token`].

mod authorize;
mod client;
mod door;
mod requests;
mod routes;
mod token;

use std::sync::Arc;

use axum::{Router, middleware, routing::get};
use hub_vault::Vault;
use hub_web::Area;

pub use door::Door;
pub use routes::router;

/// Everything about connected apps. Cheap to clone.
#[derive(Clone)]
pub struct Apps(Arc<Inner>);

struct Inner {
    vault: Vault,
    door: Door,
    areas: Vec<Area>,
    clients: client::Clients,
    requests: requests::Requests,
}

impl Apps {
    /// `areas` are the parts of the hub that features open to other apps. `only_public_web` is only false for tests
    /// and while developing, when apps describe themselves on the same computer.
    pub fn new(vault: Vault, door: Door, areas: Vec<Area>, only_public_web: bool) -> anyhow::Result<Self> {
        Ok(Self(Arc::new(Inner {
            vault,
            door,
            areas,
            clients: client::Clients::new(only_public_web)?,
            requests: requests::Requests::default(),
        })))
    }

    /// The address that leads here from the internet, if there is one.
    pub fn public_address(&self) -> Option<String> {
        self.0.door.public()
    }

    /// The address for programs on the hub's own computer.
    pub fn address_here(&self) -> String {
        self.0.door.here().to_owned()
    }

    /// Every permission there is for what is at this path, as OAuth calls them. Only some parts have a path of their own.
    fn scopes(&self, path: &str) -> Vec<String> {
        let is_there = |area: &&Area| area.path.is_some_and(|there| there.trim_matches('/') == path.trim_matches('/'));
        let own: Vec<_> = self.0.areas.iter().filter(is_there).collect();
        let areas = if own.is_empty() { self.0.areas.iter().collect() } else { own };
        areas
            .into_iter()
            .flat_map(|area| [Some(area.read()), area.can_write.then(|| area.write())])
            .flatten()
            .map(|permission| permission.to_string())
            .collect()
    }
}

/// All that is behind the door for other apps. `features` are the routes that features open for them, and whatever else
/// is there.
pub fn outside(apps: &Apps, features: Router) -> Router {
    Router::new()
        .route("/.well-known/oauth-authorization-server", get(token::about_the_hub))
        .route("/.well-known/oauth-protected-resource", get(token::about_the_root))
        .route("/.well-known/oauth-protected-resource/{*path}", get(token::about_a_part))
        .with_state(apps.clone())
        .merge(authorize::router(apps.clone()))
        .merge(token::router(apps.clone()))
        .merge(features)
        .layer(middleware::from_fn_with_state(apps.clone(), door::guard))
}
