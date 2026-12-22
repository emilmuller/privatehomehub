use std::time::Duration;

use eventsource_stream::Eventsource;
use futures::{Stream, StreamExt};
use reqwest::{RequestBuilder, Response};
use serde::Serialize;
use serde_json::Value;

use crate::{Endpoint, Error, Result};

/// A local model may need minutes to read a long conversation before it says the first word.
const LONGEST_SILENCE: Duration = Duration::from_secs(15 * 60);

/// For everything that speaks one of OpenAI's protocols.
#[derive(Clone)]
pub struct Http(reqwest::Client);

impl Default for Http {
    fn default() -> Self {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(LONGEST_SILENCE)
            .redirect(reqwest::redirect::Policy::none())
            .build();
        Self(client.expect("the settings above are valid"))
    }
}

fn url(endpoint: &Endpoint, path: &str) -> String {
    let base = endpoint.base_url.as_deref().unwrap_or("https://api.openai.com/v1");
    format!("{}{path}", base.trim_end_matches('/'))
}

fn authorized(request: RequestBuilder, endpoint: &Endpoint) -> RequestBuilder {
    match &endpoint.api_key {
        Some(key) => request.bearer_auth(key),
        None => request,
    }
}

impl Http {
    pub async fn get(&self, endpoint: &Endpoint, path: &str) -> Result<Value> {
        let request = authorized(self.0.get(url(endpoint, path)), endpoint).timeout(Duration::from_secs(30));
        checked(request).await?.json().await.map_err(Error::unavailable)
    }

    pub async fn post(&self, endpoint: &Endpoint, path: &str, body: &impl Serialize) -> Result<Response> {
        checked(authorized(self.0.post(url(endpoint, path)), endpoint).json(body)).await
    }

    /// Sends a request and reads the JSON events of the reply.
    pub async fn events(
        &self,
        endpoint: &Endpoint,
        path: &str,
        body: &Value,
    ) -> Result<impl Stream<Item = Result<Value>> + Unpin + Send + use<>> {
        let events = self.post(endpoint, path, body).await?.bytes_stream().eventsource();
        Ok(Box::pin(
            events
                .take_while(|event| {
                    let finished = event.as_ref().is_ok_and(|event| event.data == "[DONE]");
                    std::future::ready(!finished)
                })
                .map(|event| {
                    serde_json::from_str(&event.map_err(Error::unavailable)?.data).map_err(Error::unavailable)
                }),
        ))
    }
}

async fn checked(request: RequestBuilder) -> Result<Response> {
    let response = request.send().await.map_err(|error| {
        // The address can hold a key.
        let error = error.without_url();
        let cause = std::error::Error::source(&error).map(|cause| format!(": {cause}")).unwrap_or_default();
        Error::unavailable(format!("{error}{cause}"))
    })?;
    if response.status().is_success() {
        return Ok(response);
    }
    let status = response.status().as_u16();
    let seconds = response.headers().get("retry-after").and_then(|value| value.to_str().ok()?.parse().ok());
    let text = response.text().await.unwrap_or_default();
    Err(Error::from_reply(status, message_in(&text), seconds.map(Duration::from_secs)))
}

/// Finds the readable part of an error, with its code because some of our decisions need it.
pub fn message_in(text: &str) -> String {
    let Ok(body) = serde_json::from_str::<Value>(text) else { return text.trim().into() };
    let error = body.get("error").unwrap_or(&body);
    let message = error.get("message").and_then(Value::as_str).or(error.as_str()).unwrap_or(text);
    match error.get("code").and_then(Value::as_str) {
        Some(code) => format!("{message} ({code})"),
        None => message.into(),
    }
}
