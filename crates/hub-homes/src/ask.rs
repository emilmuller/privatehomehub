//! Asking other homes, and what their answers mean here.

use std::{any::TypeId, borrow::Cow, task::Poll, time::Duration};

use axum::{
    body::{Body, to_bytes},
    extract::Request,
    http::{Method, StatusCode, Uri, header::CONTENT_TYPE},
    response::Response,
};
use futures::{StreamExt, stream};
use hub_bridge::{BridgeError, Flow};
use hub_protocol::{HubKey, List, Problem, ProblemCode, known::known};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Serialize, de::DeserializeOwned};
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::{Homes, HomesError, Result};

/// How long another hub gets to begin an answer.
pub(crate) const PATIENCE: Duration = Duration::from_secs(20);
/// The same once it has a large file, which it has to put away first.
const PATIENCE_WITH_FILES: Duration = Duration::from_secs(10 * 60);

/// The largest answer that is read in one piece. What may be larger goes through [`Homes::ask`].
const LARGEST_ANSWER: usize = 8 * 1024 * 1024;

/// A list that has not come to an end by then never does.
const MOST_PIECES: usize = 2000;

impl Homes {
    /// Sends a request to a route that the other hub opens for homes, such as `/people`. Both bodies can be streams of
    /// any length. It fails at once if the home is away, and does not look at what the answer says.
    pub async fn ask(&self, home: Uuid, request: Request) -> Result<Response> {
        self.ask_hub(self.key(home)?, request, tokio::time::sleep(PATIENCE)).await
    }

    /// Like [`Self::ask`], for a body that takes a while to get there. The other hub has time until all of it has
    /// arrived, and to do something with it.
    pub async fn hand_over(&self, home: Uuid, request: Request) -> Result<Response> {
        let (last, all_sent) = oneshot::channel::<()>();
        let mut last = Some(last);
        let end = stream::poll_fn(move |_| {
            last.take();
            Poll::Ready(None)
        });
        let request = request.map(|body| Body::from_stream(body.into_data_stream().chain(end)));
        let too_long = async {
            _ = all_sent.await;
            tokio::time::sleep(PATIENCE_WITH_FILES).await;
        };
        self.ask_hub(self.key(home)?, request, too_long).await
    }

    pub(crate) async fn ask_hub(&self, hub: HubKey, mut request: Request, too_long: impl Future) -> Result<Response> {
        let path = request.uri().path_and_query().map_or("/", |path| path.as_str());
        *request.uri_mut() = Uri::try_from(format!("/v1{path}")).map_err(|_| HomesError::NotFound)?;
        let bridge = self.bridge()?;
        tokio::select! {
            answer = bridge.request(hub, request) => Ok(answer?),
            _ = too_long => Err(BridgeError::Away.into()),
        }
    }

    /// What another hub answered, or what it says went wrong. What a newer one says that this one does not know is left
    /// out, see [`known`]. Whoever expects nothing gets that, whatever it says.
    pub async fn read<T: DeserializeOwned + 'static>(answer: Response) -> Result<T> {
        let status = answer.status();
        let body = to_bytes(answer.into_body(), LARGEST_ANSWER).await.map_err(|_| HomesError::Nonsense)?;
        if !status.is_success() {
            return Err(failure(status, &body));
        }
        let expects_nothing = TypeId::of::<T>() == TypeId::of::<()>();
        let body = if body.is_empty() || expects_nothing { Cow::Borrowed(&b"null"[..]) } else { without_nul(&body) };
        if let Ok(all) = serde_json::from_slice(&body) {
            return Ok(all);
        }
        let answer = serde_json::from_slice(&body).and_then(known);
        answer.map(|(some, _)| some).map_err(|_| HomesError::Nonsense)
    }

    /// Everything on a list, however many pieces it comes in, but no more than `most`.
    pub async fn list<T: DeserializeOwned + 'static>(&self, home: Uuid, path: &str, most: usize) -> Result<Vec<T>> {
        let List { mut items, mut next } = self.get::<List<T>>(home, path).await?;
        let mark = if path.contains('?') { '&' } else { '?' };
        let mut pieces = 1;
        while let Some(after) = next.take().filter(|_| items.len() < most && pieces < MOST_PIECES) {
            let after = utf8_percent_encode(&after, NON_ALPHANUMERIC);
            let more = self.get::<List<T>>(home, &format!("{path}{mark}after={after}")).await?;
            items.extend(more.items);
            next = more.next;
            pieces += 1;
        }
        items.truncate(most);
        Ok(items)
    }

    pub async fn get<T: DeserializeOwned + 'static>(&self, home: Uuid, path: &str) -> Result<T> {
        let request = Request::get(path).body(Body::empty()).map_err(|_| HomesError::NotFound)?;
        Self::read(self.ask(home, request).await?).await
    }

    pub async fn post<T: DeserializeOwned + 'static>(
        &self,
        home: Uuid,
        path: &str,
        body: &impl Serialize,
    ) -> Result<T> {
        self.send(home, Method::POST, path, body).await
    }

    pub async fn send<T: DeserializeOwned + 'static>(
        &self,
        home: Uuid,
        method: Method,
        path: &str,
        body: &impl Serialize,
    ) -> Result<T> {
        let mut request = json(path, serde_json::to_vec(body).expect("plain data"))?;
        *request.method_mut() = method;
        Self::read(self.ask(home, request).await?).await
    }

    /// Like [`Self::post`], but it waits here until the other hub has taken it, also through restarts. What is sent this
    /// way to one home arrives in order. It can arrive twice, so the other side has to know it again.
    pub async fn post_later(&self, home: Uuid, path: &str, body: &impl Serialize) -> Result<()> {
        self.0.store.wait(home, path, &serde_json::to_vec(body).expect("plain data")).await?;
        self.deliver(home);
        Ok(())
    }

    /// Packets that may get lost. Both hubs open the flow with the same number.
    pub fn flow(&self, home: Uuid, number: u64) -> Result<Flow> {
        Ok(self.bridge()?.flow(self.key(home)?, number))
    }
}

/// JSON without the one character that no database here can write down. It means nothing to anybody, and one of them would
/// otherwise be enough to keep everything out that is in the same answer.
fn without_nul(json: &[u8]) -> Cow<'_, [u8]> {
    const NUL: &[u8] = br"\u0000";
    if !json.windows(NUL.len()).any(|some| some == NUL) {
        return json.into();
    }
    let (mut clean, mut rest) = (Vec::with_capacity(json.len()), json);
    while let Some(at) = rest.iter().position(|byte| *byte == b'\\') {
        clean.extend_from_slice(&rest[..at]);
        rest = &rest[at..];
        if let Some(after) = rest.strip_prefix(NUL) {
            rest = after;
            continue;
        }
        // Whatever is escaped here is not the beginning of something else.
        let (escaped, after) = rest.split_at(rest.len().min(2));
        clean.extend_from_slice(escaped);
        rest = after;
    }
    clean.extend_from_slice(rest);
    clean.into()
}

/// What went wrong there. The status decides, because every hub sends one. The words are for whoever knows them.
fn failure(status: StatusCode, body: &[u8]) -> HomesError {
    if matches!(status, StatusCode::NOT_IMPLEMENTED | StatusCode::METHOD_NOT_ALLOWED) {
        return HomesError::NotSupported;
    }
    let unknown = || Problem { status: 0, code: ProblemCode::Internal, title: "it did not say why".into() };
    let said = serde_json::from_slice(body).unwrap_or_else(|_| unknown());
    HomesError::Answered(Problem { status: status.as_u16(), ..said })
}

pub(crate) fn json(path: &str, body: Vec<u8>) -> Result<Request> {
    let request = Request::builder().method(Method::POST).uri(path).header(CONTENT_TYPE, "application/json");
    request.body(body.into()).map_err(|_| HomesError::NotFound)
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    fn answer(status: u16, body: &str) -> Response {
        Response::builder().status(status).body(body.to_owned().into()).unwrap()
    }

    #[derive(Debug, PartialEq, Deserialize)]
    struct Pen {
        name: String,
        #[serde(default)]
        color: Option<bool>,
    }

    #[tokio::test]
    async fn answers_of_other_versions_can_be_read() {
        let pen = |name: &str| Pen { name: name.into(), color: None };
        let read = async |body| Homes::read::<Pen>(answer(200, body)).await;
        assert_eq!(read(r#"{ "name": "a", "color": "red", "ink": 1 }"#).await.unwrap(), pen("a"));
        assert_eq!(read(r#"{ "name": "a\u0000b\\u0000\n" }"#).await.unwrap(), pen("ab\\u0000\n"));
        assert!(matches!(read("[1]").await, Err(HomesError::Nonsense)));
        assert!(matches!(read("").await, Err(HomesError::Nonsense)));
        // Whoever expects nothing does not mind.
        for body in ["", "null", r#"{ "since": "2.0" }"#, "Thank you!"] {
            Homes::read::<()>(answer(200, body)).await.unwrap();
        }
    }

    #[tokio::test]
    async fn only_a_hub_that_knows_what_it_was_asked_for_can_say_no() {
        let why = async |status, body| Homes::read::<()>(answer(status, body)).await.unwrap_err();
        let gone = why(404, r#"{ "status": 404, "code": "not_found", "title": "Not found" }"#).await;
        assert!(matches!(&gone, HomesError::Answered(problem) if problem.code == ProblemCode::NotFound));
        // Some web server that has nothing at this address. That does not mean that the thing is gone.
        let unclear = why(404, "<h1>404</h1>").await;
        assert!(matches!(&unclear, HomesError::Answered(problem) if problem.code == ProblemCode::Internal));
        let new_word = why(409, r#"{ "status": 500, "code": "io.github.anna.late", "title": "Too late" }"#).await;
        assert!(matches!(&new_word, HomesError::Answered(problem) if problem.status == 409));
        assert!(gone.is_final() && unclear.is_final() && new_word.is_final());
        for status in [501, 405] {
            assert!(matches!(why(status, "").await, HomesError::NotSupported));
        }
        for status in [429, 500, 503] {
            assert!(!why(status, "").await.is_final());
        }
    }
}
