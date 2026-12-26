//! A service where people sign in (OAuth 2.1), and the server that only lets those in.

use std::collections::{HashMap, HashSet};

use axum::{
    Form, Json, Router,
    extract::{Query, RawQuery, State},
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use data_encoding::BASE64URL_NOPAD;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::{Url, form_urlencoded};

use crate::{Pretend, stateless};

/// How a service gets to know the programs that ask for people.
#[derive(Debug, Clone, Default)]
pub enum Registration {
    /// They have a page that describes them (Client ID Metadata Document).
    #[default]
    Page,
    /// They introduce themselves (Dynamic Client Registration).
    Itself,
    /// Somebody enters them by hand, and gets these.
    ByHand { id: String, secret: String },
}

#[derive(Default)]
pub struct Service {
    pub registration: Registration,
    pub wants_more: bool,
    pub revoked: usize,
    /// Programs that have introduced themselves, with the address where they wait.
    known: HashMap<String, String>,
    /// What somebody has allowed, until the program gets a key for it.
    codes: HashMap<String, Allowed>,
    /// What each key is good for.
    access: HashMap<String, Allowed>,
    refresh: HashMap<String, Allowed>,
    used: HashSet<String>,
    last: u64,
}

#[derive(Debug, Clone)]
struct Allowed {
    client: String,
    go_back_to: String,
    challenge: String,
    scope: String,
}

impl Service {
    fn new_word(&mut self, kind: &str) -> String {
        self.last += 1;
        format!("{kind}-{}", self.last)
    }

    pub fn forget_everybody(&mut self) {
        self.access.clear();
        self.refresh.clear();
    }

    pub fn end_access(&mut self) {
        self.access.clear();
    }

    /// Looks at everything that a program has to say, as strictly as a real service.
    pub fn allow(&mut self, address: &str, page: &str) -> Result<String, String> {
        let url = Url::parse(page).map_err(|error| error.to_string())?;
        let said: HashMap<String, String> = url.query_pairs().into_owned().collect();
        let need = |name: &str| said.get(name).cloned().ok_or_else(|| format!("{name} is missing"));
        let (client, go_back_to) = (need("client_id")?, need("redirect_uri")?);
        let is_here = go_back_to.starts_with("http://127.0.0.1:");
        let is_known = match &self.registration {
            Registration::Page => client.starts_with("https://") && is_here,
            Registration::Itself => self.known.get(&client) == Some(&go_back_to),
            Registration::ByHand { id, .. } => *id == client && is_here,
        };
        if !is_known {
            return Err(format!("{client} is not known here"));
        }
        if need("code_challenge_method")? != "S256" || need("response_type")? != "code" {
            return Err("This is not safe".into());
        }
        if need("resource")? != format!("{address}/private/mcp") {
            return Err("This is for another server".into());
        }
        let (challenge, scope) = (need("code_challenge")?, need("scope")?);
        let code = self.new_word("code");
        self.codes.insert(code.clone(), Allowed { client, go_back_to, challenge, scope });
        let mut answer = form_urlencoded::Serializer::new(String::new());
        answer.append_pair("code", &code).append_pair("state", &need("state")?).append_pair("iss", address);
        Ok(answer.finish())
    }

    fn hand_out(&mut self, allowed: Allowed) -> Value {
        let (access, refresh) = (self.new_word("access"), self.new_word("refresh"));
        let scope = allowed.scope.clone();
        self.access.insert(access.clone(), allowed.clone());
        self.refresh.insert(refresh.clone(), allowed);
        json!({
            "access_token": access, "token_type": "Bearer", "expires_in": 3600, "refresh_token": refresh, "scope": scope,
        })
    }

    fn token(&mut self, address: &str, said: &HashMap<String, String>) -> Result<Value, &'static str> {
        let get = |name: &str| said.get(name).map(String::as_str).unwrap_or_default();
        if let Registration::ByHand { secret, .. } = &self.registration
            && get("client_secret") != secret
        {
            return Err("invalid_client");
        }
        if get("resource") != format!("{address}/private/mcp") {
            return Err("invalid_target");
        }
        match get("grant_type") {
            "authorization_code" => {
                let allowed = self.codes.remove(get("code")).ok_or("invalid_grant")?;
                let challenge = BASE64URL_NOPAD.encode(&Sha256::digest(get("code_verifier")));
                let is_same = allowed.client == get("client_id") && allowed.go_back_to == get("redirect_uri");
                if !is_same || challenge != allowed.challenge {
                    return Err("invalid_grant");
                }
                Ok(self.hand_out(allowed))
            }
            "refresh_token" => {
                let old = get("refresh_token").to_owned();
                // Each works once.
                let allowed = self.refresh.remove(&old).ok_or("invalid_grant")?;
                self.used.insert(old);
                Ok(self.hand_out(allowed))
            }
            _ => Err("unsupported_grant_type"),
        }
    }
}

pub fn router() -> Router<Pretend> {
    Router::new()
        .route("/.well-known/oauth-protected-resource/private/mcp", get(about_server))
        .route("/.well-known/oauth-authorization-server", get(about_service))
        .route("/register", post(register))
        .route("/authorize", get(page))
        .route("/allow", get(allow))
        .route("/token", post(token))
        .route("/revoke", post(revoke))
}

async fn about_server(State(pretend): State<Pretend>) -> Json<Value> {
    let address = &pretend.address;
    Json(json!({
        "resource": format!("{address}/private/mcp"), "authorization_servers": [address],
        "scopes_supported": ["notes:read"], "resource_name": "Private notebook",
    }))
}

async fn about_service(State(pretend): State<Pretend>) -> Json<Value> {
    let address = &pretend.address;
    let registration = pretend.lock().service.registration.clone();
    let mut about = json!({
        "issuer": address,
        "authorization_endpoint": format!("{address}/authorize"),
        "token_endpoint": format!("{address}/token"),
        "revocation_endpoint": format!("{address}/revoke"),
        "response_types_supported": ["code"],
        "code_challenge_methods_supported": ["S256"],
        "scopes_supported": ["notes:read", "notes:delete", "offline_access"],
        "token_endpoint_auth_methods_supported": ["none", "client_secret_post"],
        "authorization_response_iss_parameter_supported": true,
    });
    match registration {
        Registration::Page => about["client_id_metadata_document_supported"] = true.into(),
        Registration::Itself => about["registration_endpoint"] = format!("{address}/register").into(),
        Registration::ByHand { .. } => {}
    }
    Json(about)
}

async fn register(State(pretend): State<Pretend>, Json(about): Json<Value>) -> Response {
    let mut notebook = pretend.lock();
    let service = &mut notebook.service;
    let go_back_to = about["redirect_uris"][0].as_str().unwrap_or_default().to_owned();
    if !matches!(service.registration, Registration::Itself) || about["application_type"] != "native" {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid_client_metadata" }))).into_response();
    }
    let id = service.new_word("client");
    service.known.insert(id.clone(), go_back_to.clone());
    (StatusCode::CREATED, Json(json!({ "client_id": id, "redirect_uris": [go_back_to] }))).into_response()
}

async fn page(RawQuery(query): RawQuery) -> Html<String> {
    let query = query.unwrap_or_default().replace(['"', '<'], "");
    Html(format!(
        "<!doctype html><title>Private notebook</title><h1>Private notebook</h1>\
         <p>Private Home Hub wants to read your notes.</p><a href=\"/allow?{query}\">Allow</a>"
    ))
}

async fn allow(
    State(pretend): State<Pretend>,
    RawQuery(query): RawQuery,
    Query(said): Query<HashMap<String, String>>,
) -> Response {
    match pretend.allow(&format!("{}/authorize?{}", pretend.address, query.unwrap_or_default())) {
        Ok(answer) => {
            let to = said.get("redirect_uri").cloned().unwrap_or_default();
            Redirect::to(&format!("{to}?{answer}")).into_response()
        }
        Err(why) => (StatusCode::BAD_REQUEST, why).into_response(),
    }
}

async fn token(State(pretend): State<Pretend>, Form(said): Form<HashMap<String, String>>) -> Response {
    match pretend.lock().service.token(&pretend.address, &said) {
        Ok(tokens) => ([(header::CACHE_CONTROL, "no-store")], Json(tokens)).into_response(),
        Err(why) => (StatusCode::BAD_REQUEST, Json(json!({ "error": why }))).into_response(),
    }
}

async fn revoke(State(pretend): State<Pretend>, Form(said): Form<HashMap<String, String>>) -> StatusCode {
    let mut notebook = pretend.lock();
    let token = said.get("token").cloned().unwrap_or_default();
    if notebook.service.refresh.remove(&token).is_some() {
        notebook.service.revoked += 1;
    }
    StatusCode::OK
}

/// The server for people who have signed in.
pub async fn private(State(pretend): State<Pretend>, headers: HeaderMap, Json(asked): Json<Value>) -> Response {
    let token = headers.get(header::AUTHORIZATION).and_then(|value| value.to_str().ok()?.strip_prefix("Bearer "));
    let (allowed, wants_more) = {
        let notebook = pretend.lock();
        (token.and_then(|token| notebook.service.access.get(token).cloned()), notebook.service.wants_more)
    };
    let about = format!("{}/.well-known/oauth-protected-resource/private/mcp", pretend.address);
    let Some(allowed) = allowed else {
        let challenge = format!("Bearer resource_metadata=\"{about}\", scope=\"notes:read\"");
        return (StatusCode::UNAUTHORIZED, [(header::WWW_AUTHENTICATE, challenge)]).into_response();
    };
    let may_delete = allowed.scope.split(' ').any(|scope| scope == "notes:delete");
    if wants_more && asked["params"]["name"] == "delete_notes" && !may_delete {
        let challenge =
            format!("Bearer error=\"insufficient_scope\", scope=\"notes:delete\", resource_metadata=\"{about}\"");
        return (StatusCode::FORBIDDEN, [(header::WWW_AUTHENTICATE, challenge)]).into_response();
    }
    stateless(&pretend, &headers, &asked)
}
