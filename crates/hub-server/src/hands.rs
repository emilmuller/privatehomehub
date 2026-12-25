//! The hub's own requests to itself, for what the AI does for somebody.

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, header::CONTENT_TYPE},
};
use futures::future::BoxFuture;
use hub_agent::{Hands, HubRequest};
use hub_vault::Vault;
use hub_web::FromWithin;
use serde_json::Value;
use tower::ServiceExt;
use uuid::Uuid;

const LARGEST_ANSWER: usize = 8 * 1024 * 1024;

/// Asks the same routes as the apps do.
pub struct Inside {
    pub router: Router,
    pub vault: Vault,
}

impl Hands for Inside {
    fn ask(&self, user: Uuid, request: HubRequest) -> BoxFuture<'_, anyhow::Result<(u16, Value)>> {
        Box::pin(async move {
            let who = self.vault.without_device(user).await?;
            let who = who.ok_or_else(|| anyhow::anyhow!("this account does not exist any more"))?;
            let builder = Request::builder()
                .method(request.method)
                .uri(format!("/v1{}", request.path))
                .extension(FromWithin(who));
            let request = match &request.body {
                Some(body) => {
                    builder.header(CONTENT_TYPE, "application/json").body(serde_json::to_vec(body)?.into())?
                }
                None => builder.body(Body::empty())?,
            };
            let response = self.router.clone().oneshot(request).await?;
            let status = response.status().as_u16();
            let body = to_bytes(response.into_body(), LARGEST_ANSWER).await?;
            // What was wrong with a request can also come in plain words.
            let words = || String::from_utf8_lossy(&body).into_owned().into();
            let answer =
                if body.is_empty() { Value::Null } else { serde_json::from_slice(&body).unwrap_or_else(|_| words()) };
            Ok((status, answer))
        })
    }
}
