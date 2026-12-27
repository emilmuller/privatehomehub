use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use eventsource_stream::Eventsource;
use futures::{AsyncBufReadExt, StreamExt, TryStreamExt, stream::BoxStream};
use reqwest::{RequestBuilder, Response};
use serde::Serialize;
use serde_json::Value;

use crate::{Endpoint, Error, Model, Result, chat, lm_studio, ollama, wants::Wants};

/// A model at home may need minutes to read a long conversation before it says the first word.
const LONGEST_SILENCE: Duration = Duration::from_secs(15 * 60);

/// The services of Claude and OpenAI say something all the time, also while the model thinks. When they stop, nothing
/// comes any more, and somebody else can take over.
const LONGEST_SILENCE_OF_A_SERVICE: Duration = Duration::from_secs(2 * 60);

/// Whoever does not even say hello by then is not there.
pub const LONGEST_KNOCK: Duration = Duration::from_secs(10);

/// How long to wait for the next sign of life.
pub fn patience(endpoint: &Endpoint) -> Duration {
    if endpoint.is_original() { LONGEST_SILENCE_OF_A_SERVICE } else { LONGEST_SILENCE }
}

/// What answers at an address at home. All of them speak the language of OpenAI, but some need more than that.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Program {
    Ollama,
    LmStudio,
    Other,
}

/// For everything that speaks one of OpenAI's protocols.
#[derive(Clone)]
pub struct Http {
    patient: reqwest::Client,
    of_a_service: reqwest::Client,
    /// What the services of some models want, by their address and the name of the model.
    wants: Arc<Mutex<HashMap<(Option<String>, String), Wants>>>,
    /// Which program answers at an address, and when it was asked.
    programs: Arc<Mutex<HashMap<String, (Instant, Program)>>>,
    pub(crate) loaded: Arc<futures::lock::Mutex<lm_studio::Loaded>>,
}

impl Default for Http {
    fn default() -> Self {
        let client = |silence| {
            let client = reqwest::Client::builder()
                .connect_timeout(LONGEST_KNOCK)
                .read_timeout(silence)
                .redirect(reqwest::redirect::Policy::none())
                .build();
            client.expect("the settings above are valid")
        };
        let (patient, of_a_service) = (client(LONGEST_SILENCE), client(LONGEST_SILENCE_OF_A_SERVICE));
        Self { patient, of_a_service, wants: Arc::default(), programs: Arc::default(), loaded: Arc::default() }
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
    fn client(&self, endpoint: &Endpoint) -> &reqwest::Client {
        if patience(endpoint) == LONGEST_SILENCE { &self.patient } else { &self.of_a_service }
    }

    pub fn wants(&self, model: &Model) -> Wants {
        let one = (model.endpoint.base_url.clone(), model.name.clone());
        self.wants.lock().unwrap_or_else(PoisonError::into_inner).get(&one).copied().unwrap_or_default()
    }

    pub fn wants_from_now_on(&self, model: &Model, wants: Wants) {
        let one = (model.endpoint.base_url.clone(), model.name.clone());
        self.wants.lock().unwrap_or_else(PoisonError::into_inner).insert(one, wants);
    }

    pub async fn get(&self, endpoint: &Endpoint, path: &str) -> Result<Value> {
        let request =
            authorized(self.client(endpoint).get(url(endpoint, path)), endpoint).timeout(Duration::from_secs(30));
        checked(request).await?.json().await.map_err(Error::unavailable)
    }

    pub async fn post(&self, endpoint: &Endpoint, path: &str, body: &impl Serialize) -> Result<Response> {
        checked(authorized(self.client(endpoint).post(url(endpoint, path)), endpoint).json(body)).await
    }

    /// Which program answers at an address at home, and where it speaks its own language. It could be another one after a
    /// while. None if there is no answer.
    pub async fn program(&self, endpoint: &Endpoint) -> Option<(Program, Endpoint)> {
        const KNOWN_FOR: Duration = Duration::from_secs(60 * 60);
        let own = endpoint.own_address()?;
        let root = own.base_url.as_deref()?;
        let known = self.programs.lock().unwrap_or_else(PoisonError::into_inner).get(root).copied();
        if let Some((_, program)) = known.filter(|(since, _)| since.elapsed() < KNOWN_FOR) {
            return Some((program, own));
        }
        let ask = async |path| match self.get(&own, path).await {
            Ok(about) => Some(about),
            Err(Error::Unreachable(_) | Error::Unavailable { .. }) => None,
            Err(_) => Some(Value::Null),
        };
        let program = if ask("/api/version").await?["version"].is_string() {
            Program::Ollama
        } else if ask(lm_studio::MODELS).await?["models"].is_array() {
            Program::LmStudio
        } else {
            Program::Other
        };
        let mut all = self.programs.lock().unwrap_or_else(PoisonError::into_inner);
        all.insert(root.into(), (Instant::now(), program));
        Some((program, own))
    }

    /// Sends a request and reads the JSON events of the reply.
    pub async fn events(&self, model: &Model, path: &str, body: &Value) -> Result<BoxStream<'static, Result<Value>>> {
        match self.program(&model.endpoint).await {
            Some((Program::Ollama, own)) if path == chat::PATH => {
                let answer = self.post(&own, "/api/chat", &ollama::request(body.clone(), model)).await?;
                let lines = answer.bytes_stream().map_err(io::Error::other).into_async_read().lines();
                return Ok(lines
                    .map(|line| {
                        let line = line.map_err(Error::unavailable)?;
                        Ok(ollama::event(serde_json::from_str(&line).map_err(Error::unavailable)?))
                    })
                    .boxed());
            }
            Some((Program::LmStudio, own)) => lm_studio::make_room(self, &own, model).await,
            _ => {}
        }
        let events = self.post(&model.endpoint, path, body).await?.bytes_stream().eventsource();
        Ok(events
            .take_while(|event| {
                let finished = event.as_ref().is_ok_and(|event| event.data == "[DONE]");
                std::future::ready(!finished)
            })
            .map(|event| {
                let event = event.map_err(Error::unavailable)?;
                serde_json::from_str(&event.data).map_err(|error| match event.event.as_str() {
                    // LM Studio sends only the words.
                    "error" => Error::from_reply(0, event.data, None),
                    _ => Error::unavailable(error),
                })
            })
            .boxed())
    }
}

async fn checked(request: RequestBuilder) -> Result<Response> {
    let response = request.send().await.map_err(|error| {
        // The address can hold a key.
        let error = error.without_url();
        let cause = std::error::Error::source(&error).map(|cause| format!(": {cause}")).unwrap_or_default();
        let message = format!("{error}{cause}");
        if error.is_connect() { Error::Unreachable(message) } else { Error::unavailable(message) }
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
    // Claude has the code further down, and says only there that an account has reached its limit.
    let code = [&error["code"], &error["details"]["error_code"]].into_iter().find_map(Value::as_str);
    match code {
        Some(code) => format!("{message} ({code})"),
        None => message.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::message_in;

    #[test]
    fn errors_say_what_is_wrong() {
        let limit = r#"{"type":"error","error":{"type":"rate_limit_error","message":"Limit reached","details":{"error_code":"enforced_spend_limit_reached"}}}"#;
        assert_eq!(message_in(limit), "Limit reached (enforced_spend_limit_reached)");
        assert_eq!(
            message_in(r#"{"error":{"message":"No credit","code":"insufficient_quota"}}"#),
            "No credit (insufficient_quota)"
        );
        assert_eq!(message_in(r#"{"error":"model not found"}"#), "model not found");
        assert_eq!(message_in("Bad gateway\n"), "Bad gateway");
    }
}
