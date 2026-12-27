//! Signing in to a server on the page of its service (OAuth 2.1, the way MCP 2026-07-28 describes it).
//!
//! The server says where people sign in. The app of the person opens that page and waits on their own device for the
//! answer, so the hub needs no address that the internet can reach. The hub swaps the answer for a key, keeps it in the
//! safe and renews it by itself.
//!
//! A service wants to know which program asks. The hub has these ways to say so, and takes the first that works there:
//! the name that somebody got for it there by hand, the address of a page that describes it, or introducing itself.

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use async_trait::async_trait;
use hub_internet::owner_of;
use hub_protocol::connectors::HubThere;
use hub_safe::Safe;
use rmcp::transport::{
    AuthorizationManager,
    auth::{
        AuthError, AuthorizationCallback, AuthorizationMetadata, CredentialStore, OAuthClientConfig,
        OAuthTokenResponse, StoredCredentials,
    },
};
use serde::{Deserialize, Serialize};
use url::{Url, form_urlencoded};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::outside::Reach;

/// What services call the hub that introduces itself.
const NAME: &str = "Private Home Hub";

/// Nobody needs longer to sign in.
pub const PATIENCE: Duration = Duration::from_secs(20 * 60);

/// What gets the hub into a server for one person.
#[derive(Clone, Serialize, Deserialize)]
struct Key {
    client: HubThere,
    /// Where the service hands out new ones.
    service: AuthorizationMetadata,
    credentials: StoredCredentials,
}

/// Keeps one key in the safe.
#[derive(Clone)]
pub struct Keeper {
    safe: Safe,
    /// Its name in the safe.
    name: String,
    /// What the hub and its service are called, for a key that comes for the first time.
    from: Option<(HubThere, AuthorizationMetadata)>,
}

impl Keeper {
    pub fn new(safe: &Safe, name: String) -> Self {
        Self { safe: safe.clone(), name, from: None }
    }

    fn key(&self) -> Result<Option<Key>, AuthError> {
        let trouble = |error: String| AuthError::CredentialStoreError(error);
        let Some(text) = self.safe.get(&self.name).map_err(|error| trouble(error.to_string()))? else {
            return Ok(None);
        };
        serde_json::from_str(&text).map(Some).map_err(|error| trouble(error.to_string()))
    }

    pub fn is_there(&self) -> bool {
        self.key().ok().flatten().is_some_and(|key| key.credentials.token_response.is_some())
    }

    /// What the service lets the hub do, in its own words.
    fn granted(&self) -> Vec<String> {
        self.key().ok().flatten().map(|key| key.credentials.granted_scopes).unwrap_or_default()
    }

    /// Lets the hub into a server with this key. `None` if there is none that is of any use.
    pub async fn open(&self, reach: &Reach, address: &str) -> Result<Option<AuthorizationManager>, AuthError> {
        let Some(key) = self.key()? else { return Ok(None) };
        let mut manager = self.manager(reach, address).await?;
        // Asks the server again where people sign in, because it may have moved. That is no reason to fail.
        let is_open = match manager.initialize_from_store().await {
            Ok(is_open) => is_open,
            Err(error) => {
                tracing::info!("A server does not say where to sign in, so the hub goes where it went before: {error}");
                manager.set_metadata(key.service.clone());
                manager.initialize_from_store().await?
            }
        };
        if is_open && let Some(secret) = &key.client.secret {
            let client = OAuthClientConfig::new(&key.client.id, address).with_client_secret(secret);
            manager.configure_client(client)?;
        }
        Ok(is_open.then_some(manager))
    }

    pub async fn manager(&self, reach: &Reach, address: &str) -> Result<AuthorizationManager, AuthError> {
        let mut manager = AuthorizationManager::new_with_oauth_http_client(address, Arc::new(reach.clone())).await?;
        manager.set_credential_store(self.clone());
        Ok(manager)
    }

    /// Forgets the key, and tells the service that nobody needs it any more.
    pub async fn throw_away(&self, reach: &Reach) -> Result<(), hub_safe::Error> {
        let key = self.key().ok().flatten();
        self.safe.remove(&self.name)?;
        if let Some(key) = key
            && let Err(error) = revoke(&key, reach).await
        {
            tracing::info!("A service was not told that a key is not needed any more: {error}");
        }
        Ok(())
    }
}

#[async_trait]
impl CredentialStore for Keeper {
    async fn load(&self) -> Result<Option<StoredCredentials>, AuthError> {
        Ok(self.key()?.map(|key| key.credentials))
    }

    async fn save(&self, credentials: StoredCredentials) -> Result<(), AuthError> {
        let from = match &self.from {
            Some(from) => Some(from.clone()),
            None => self.key()?.map(|key| (key.client, key.service)),
        };
        // Somebody signed out while the hub was renewing the key.
        let Some((client, service)) = from else { return Ok(()) };
        let text = serde_json::to_string(&Key { client, service, credentials }).map(Zeroizing::new);
        let text = text.map_err(|error| AuthError::CredentialStoreError(error.to_string()))?;
        self.safe.put(&self.name, &text).map_err(|error| AuthError::CredentialStoreError(error.to_string()))
    }

    async fn clear(&self) -> Result<(), AuthError> {
        self.safe.remove(&self.name).map_err(|error| AuthError::CredentialStoreError(error.to_string()))
    }

    async fn on_refresh_token_rejected(&self, credentials: &StoredCredentials) -> Result<(), AuthError> {
        let is_same = |one: &StoredCredentials| one.token_received_at == credentials.token_received_at;
        if self.load().await?.as_ref().is_some_and(is_same) { self.clear().await } else { Ok(()) }
    }
}

/// RFC 7009.
async fn revoke(key: &Key, reach: &Reach) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let Some(address) = key.service.additional_fields.get("revocation_endpoint").and_then(|to| to.as_str()) else {
        return Ok(());
    };
    let address = reach.check(address)?;
    let tokens = serde_json::to_value(&key.credentials.token_response)?;
    let kind = if tokens["refresh_token"].is_string() { "refresh_token" } else { "access_token" };
    let Some(token) = tokens[kind].as_str() else { return Ok(()) };
    let form = {
        let mut form = form_urlencoded::Serializer::new(String::new());
        form.append_pair("token", token).append_pair("token_type_hint", kind).append_pair("client_id", &key.client.id);
        form.extend_pairs(key.client.secret.iter().map(|secret| ("client_secret", secret)));
        form.finish()
    };
    let request = reach.client.post(address).timeout(Duration::from_secs(15));
    let request = request.header(http::header::CONTENT_TYPE, "application/x-www-form-urlencoded").body(form);
    request.send().await?.error_for_status()?;
    Ok(())
}

/// Somebody who is on the page of a service right now.
pub struct Visit {
    pub user: Uuid,
    pub connector: Uuid,
    pub address: String,
    /// The answer that belongs to it contains this.
    pub state: String,
    pub since: Instant,
    manager: AuthorizationManager,
    go_back_to: String,
}

pub enum NoVisit {
    /// Somebody has to make the hub known there first.
    Register { site: String, go_back_to: String },
    /// In words for people.
    Trouble(String),
}

impl From<AuthError> for NoVisit {
    fn from(error: AuthError) -> Self {
        Self::Trouble(why(&error))
    }
}

pub struct Wish<'a> {
    pub user: Uuid,
    pub connector: Uuid,
    pub address: &'a str,
    /// Where the app waits on the device of the person.
    pub port: u16,
    /// What the server said when it did not let the hub in.
    pub challenge: Option<&'a str>,
    /// What to ask for, if somebody said so.
    pub scopes: &'a [String],
    /// What the hub is called there, if somebody made it known.
    pub client: Option<HubThere>,
    /// The page that describes the hub.
    pub page: Option<&'a str>,
}

/// Prepares the page on which somebody signs in.
pub async fn begin(keeper: &Keeper, reach: &Reach, wish: Wish<'_>) -> Result<Visit, NoVisit> {
    let go_back_to = format!("http://127.0.0.1:{}/callback", wish.port);
    let mut manager = keeper.manager(reach, wish.address).await?;
    let found = manager.resolve_metadata_from_challenge(wish.challenge).await?;
    if !found.source.is_discovered() && wish.challenge.is_none() {
        return Err(NoVisit::Trouble("This server doesn't say where to sign in".into()));
    }
    let service = found.metadata;
    manager.set_metadata(service.clone());
    let mut scopes =
        if wish.scopes.is_empty() { manager.select_initial_scopes(&[]).await } else { wish.scopes.to_vec() };
    // Whoever needs more keeps what they have.
    if wish.challenge.is_some_and(|said| said.contains("insufficient_scope")) {
        scopes.extend(keeper.granted());
        scopes.sort();
        scopes.dedup();
    }
    let names: Vec<&str> = scopes.iter().map(String::as_str).collect();
    let reads_pages = service.additional_fields.get("client_id_metadata_document_supported") == Some(&true.into());
    let client = match (wish.client, wish.page.filter(|_| reads_pages)) {
        (Some(known), _) => known,
        (None, Some(page)) => HubThere { id: page.to_owned(), secret: None },
        (None, None) if service.registration_endpoint.is_some() => {
            let registered = manager.register_client(NAME, &go_back_to, &names).await;
            let registered = registered.map_err(|error| {
                tracing::info!("A service did not want to know the hub: {error}");
                NoVisit::Register { site: site(&service), go_back_to: go_back_to.clone() }
            })?;
            HubThere { id: registered.client_id, secret: registered.client_secret }
        }
        (None, None) => return Err(NoVisit::Register { site: site(&service), go_back_to }),
    };
    let mut config = OAuthClientConfig::new(&client.id, &go_back_to).with_scopes(scopes.clone());
    if let Some(secret) = &client.secret {
        config = config.with_client_secret(secret);
    }
    manager.configure_client(config)?;
    manager.set_credential_store(Keeper { from: Some((client, service)), ..keeper.clone() });
    let address = manager.get_authorization_url(&names).await?;
    let state = Url::parse(&address)
        .ok()
        .and_then(|url| url.query_pairs().find(|(name, _)| name == "state").map(|(_, value)| value.into_owned()));
    let state = state.ok_or_else(|| NoVisit::Trouble("The page to sign in has no safe address".into()))?;
    if reach.check(&address).is_err() {
        return Err(NoVisit::Trouble("The page to sign in has no safe address".into()));
    }
    let (user, connector, since) = (wish.user, wish.connector, Instant::now());
    Ok(Visit { user, connector, address, state, since, manager, go_back_to })
}

fn site(service: &AuthorizationMetadata) -> String {
    let address = service.issuer.as_deref().unwrap_or(&service.authorization_endpoint);
    owner_of(address).unwrap_or_default()
}

impl Visit {
    /// Takes what the page answered. Then the key is in the safe.
    pub async fn finish(self, answer: &str) -> Result<OAuthTokenResponse, String> {
        let said: HashMap<String, String> = form_urlencoded::parse(answer.as_bytes()).into_owned().collect();
        if said.get("state") != Some(&self.state) {
            return Err("This response belongs to another sign-in. Please try again".into());
        }
        if let Some(error) = said.get("error") {
            tracing::info!("Nobody was let in to a server: {error}");
            return Err(match (error.as_str(), said.get("error_description")) {
                ("access_denied", _) | (_, None) => "Access was denied".into(),
                (_, Some(more)) => format!("The service refused the sign-in: {more}"),
            });
        }
        let said = AuthorizationCallback::from_redirect_url(&format!("{}?{answer}", self.go_back_to));
        let said = said.map_err(|error| why(&error))?;
        let AuthorizationCallback { code, csrf_token, issuer, .. } = said;
        let exchanged = self.manager.exchange_code_for_token_with_issuer(&code, &csrf_token, issuer.as_deref());
        exchanged.await.map_err(|error| why(&error))
    }
}

/// In words for people.
fn why(error: &AuthError) -> String {
    tracing::info!("Signing in to a server did not work: {error}");
    match error {
        AuthError::PkceUnsupported => "The service has no safe way to sign in".into(),
        AuthError::AuthorizationServerMismatch { .. } | AuthError::AuthorizationServerMissingIssuer { .. } => {
            "The answer came from another service than expected, so the hub did not use it".into()
        }
        AuthError::NoAuthorizationSupport => "This server doesn't say where to sign in".into(),
        AuthError::ProtectedResourceMetadataInvalid { .. } => {
            "What the server says about signing in belongs to another address".into()
        }
        AuthError::CredentialStoreError(_) => "The hub can't keep the key".into(),
        AuthError::DiscoveryRequestFailed { .. } | AuthError::HttpError(_) => {
            "The page to sign in can't be reached. Please try again later".into()
        }
        other => format!("The service did not let the hub in: {other}"),
    }
}
