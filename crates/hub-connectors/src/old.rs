//! The first way in which MCP went over HTTP: one connection on which the server talks, and an address where it listens.
//!
//! It is long out of date (2024-11-05), but some servers still know no other.

use std::{collections::HashMap, time::Duration};

use eventsource_stream::Eventsource;
use futures::{Stream, StreamExt, stream::BoxStream};
use http::{HeaderName, HeaderValue, header::ACCEPT};
use hub_internet::reqwest::{self, RequestBuilder};
use rmcp::{
    RoleClient,
    service::{RxJsonRpcMessage, TxJsonRpcMessage},
    transport::{Transport, auth::AuthClient},
};
use url::Url;

use crate::outside::Reach;

const PATIENCE: Duration = Duration::from_secs(20);

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct Trouble(String);

/// What goes along with every request.
#[derive(Clone)]
pub struct Along {
    pub headers: HashMap<HeaderName, HeaderValue>,
    /// Knows the key that somebody got by signing in.
    pub key: Option<AuthClient<reqwest::Client>>,
}

impl Along {
    async fn with(&self, request: RequestBuilder) -> RequestBuilder {
        let mut request = request;
        for (name, value) in &self.headers {
            request = request.header(name, value);
        }
        match &self.key {
            Some(key) => match key.get_access_token().await {
                Ok(token) => request.bearer_auth(token),
                Err(_) => request,
            },
            None => request,
        }
    }
}

pub struct Old {
    reach: Reach,
    along: Along,
    /// Where the server listens.
    to: Url,
    events: BoxStream<'static, String>,
}

/// Connects to a server that speaks this. `None` if it does not.
pub async fn connect(reach: &Reach, address: &Url, along: Along) -> Option<Old> {
    let request = reach.client.get(address.clone()).header(ACCEPT, "text/event-stream");
    let answer = tokio::time::timeout(PATIENCE, along.with(request).await.send()).await.ok()?.ok()?;
    let kind = answer.headers().get(http::header::CONTENT_TYPE)?.to_str().ok()?;
    if !answer.status().is_success() || !kind.starts_with("text/event-stream") {
        return None;
    }
    let mut events = answer.bytes_stream().eventsource().filter_map(|event| std::future::ready(event.ok())).boxed();
    let first = tokio::time::timeout(PATIENCE, events.next()).await.ok()??;
    let to = address.join(first.data.trim()).ok().filter(|to| first.event == "endpoint" && is_same(to, address))?;
    let events = messages(events).boxed();
    Some(Old { reach: reach.clone(), along, to, events })
}

/// Keys only go where somebody meant them to go.
fn is_same(one: &Url, other: &Url) -> bool {
    one.origin() == other.origin()
}

fn messages(events: impl Stream<Item = eventsource_stream::Event> + Send + 'static) -> impl Stream<Item = String> {
    events.filter(|event| std::future::ready(event.event == "message")).map(|event| event.data)
}

impl Transport<RoleClient> for Old {
    type Error = Trouble;

    fn send(
        &mut self,
        message: TxJsonRpcMessage<RoleClient>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'static {
        let (client, to, along) = (self.reach.client.clone(), self.to.clone(), self.along.clone());
        async move {
            let request = along.with(client.post(to).json(&message)).await;
            let answer = request.timeout(PATIENCE).send().await.map_err(|error| Trouble(error.to_string()))?;
            if answer.status().is_success() { Ok(()) } else { Err(Trouble(answer.status().to_string())) }
        }
    }

    async fn receive(&mut self) -> Option<RxJsonRpcMessage<RoleClient>> {
        loop {
            let text = self.events.next().await?;
            match serde_json::from_str(&text) {
                Ok(message) => return Some(message),
                Err(error) => tracing::info!("A server said something that is no message: {error}"),
            }
        }
    }

    async fn close(&mut self) -> Result<(), Self::Error> {
        self.events = futures::stream::empty().boxed();
        Ok(())
    }
}
