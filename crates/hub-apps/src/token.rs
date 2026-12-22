//! What apps read about the hub, and where they get their tokens.

use aws_lc_rs::{constant_time::verify_slices_are_equal, digest};
use axum::{
    Extension, Form, Json, Router,
    extract::{FromRef, Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
};
use data_encoding::BASE64URL_NOPAD;
use hub_protocol::apps::Allowed;
use hub_vault::{NewConnection, Tokens, VaultError};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Apps, door::Reached};

pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Apps: FromRef<S>,
{
    Router::new().route("/oauth/token", post(token)).route("/oauth/revoke", post(revoke))
}

/// RFC 8414. There is no registration: apps are known by the address of their description.
pub async fn about_the_hub(State(apps): State<Apps>, Extension(Reached(issuer)): Extension<Reached>) -> Json<Value> {
    Json(json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{issuer}/oauth/authorize"),
        "token_endpoint": format!("{issuer}/oauth/token"),
        "revocation_endpoint": format!("{issuer}/oauth/revoke"),
        "response_types_supported": ["code"],
        "response_modes_supported": ["query"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
        "revocation_endpoint_auth_methods_supported": ["none"],
        "client_id_metadata_document_supported": true,
        "authorization_response_iss_parameter_supported": true,
        "scopes_supported": apps.scopes(),
    }))
}

/// RFC 9728, for the hub as a whole.
pub async fn about_the_root(state: State<Apps>, reached: Extension<Reached>) -> Json<Value> {
    about_a_part(state, reached, Path(String::new())).await
}

/// RFC 9728, for one address such as `/mcp`. What an app may do depends on its permissions and not on the address.
pub async fn about_a_part(
    State(apps): State<Apps>,
    Extension(Reached(hub)): Extension<Reached>,
    Path(path): Path<String>,
) -> Json<Value> {
    let resource = if path.is_empty() { hub.clone() } else { format!("{hub}/{path}") };
    Json(json!({
        "resource": resource,
        "resource_name": "Private Home Hub",
        "authorization_servers": [hub],
        "scopes_supported": apps.scopes(),
        "bearer_methods_supported": ["header"],
    }))
}

#[derive(Deserialize)]
struct TokenRequest {
    grant_type: String,
    #[serde(default)]
    client_id: String,
    code: Option<String>,
    redirect_uri: Option<String>,
    code_verifier: Option<String>,
    refresh_token: Option<String>,
    resource: Option<String>,
}

fn refused(error: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({ "error": error }))).into_response()
}

async fn token(State(apps): State<Apps>, Form(request): Form<TokenRequest>) -> Response {
    if request.resource.as_ref().is_some_and(|resource| !apps.0.door.leads_here(resource)) {
        return refused("invalid_target");
    }
    let tokens = match request.grant_type.as_str() {
        "authorization_code" => first_tokens(&apps, &request).await,
        "refresh_token" => match &request.refresh_token {
            Some(token) => apps.0.vault.refresh_app(&request.client_id, token).await,
            None => return refused("invalid_request"),
        },
        _ => return refused("unsupported_grant_type"),
    };
    match tokens {
        Ok(Some(tokens)) => Json(json!({
            "access_token": tokens.access,
            "token_type": "Bearer",
            "expires_in": tokens.access_seconds,
            "refresh_token": tokens.refresh,
            "scope": apps.scopes_of(&tokens.allowed),
        }))
        .into_response(),
        Ok(None) => refused("invalid_grant"),
        Err(error) => {
            tracing::error!("An app got no tokens: {error}");
            (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "server_error" }))).into_response()
        }
    }
}

/// Empty if the code, or anything about the app that brings it, is not what was promised.
async fn first_tokens(apps: &Apps, request: &TokenRequest) -> Result<Option<Tokens>, VaultError> {
    let Some(granted) = request.code.as_deref().and_then(|code| apps.0.requests.redeem(code)) else {
        return Ok(None);
    };
    let verifier = request.code_verifier.as_deref().unwrap_or_default();
    let challenge = BASE64URL_NOPAD.encode(digest::digest(&digest::SHA256, verifier.as_bytes()).as_ref());
    let same_app = request.client_id == granted.client_id
        && request.redirect_uri.as_ref().is_none_or(|uri| *uri == granted.redirect_uri)
        && verify_slices_are_equal(challenge.as_bytes(), granted.challenge.as_bytes()).is_ok();
    if !same_app {
        return Ok(None);
    }
    let connection = NewConnection {
        user_id: granted.user_id,
        name: &granted.name,
        client_id: Some(&granted.client_id),
        allowed: &granted.allowed,
    };
    apps.0.vault.connect_with_tokens(connection).await.map(Some)
}

#[derive(Deserialize)]
struct Revoke {
    token: String,
}

/// RFC 7009: the app itself disconnects, for example because somebody removed the hub there.
async fn revoke(State(apps): State<Apps>, Form(request): Form<Revoke>) -> Result<StatusCode, hub_web::ApiError> {
    apps.0.vault.app_leaves(&request.token).await?;
    Ok(StatusCode::OK)
}

impl Apps {
    fn scopes_of(&self, allowed: &Allowed) -> String {
        let all = self.0.areas.iter().flat_map(|area| [area.read(), area.write()]);
        let granted = all.filter(|permission| allowed.includes(permission.area, permission.access));
        granted.map(|permission| permission.to_string()).collect::<Vec<_>>().join(" ")
    }
}
