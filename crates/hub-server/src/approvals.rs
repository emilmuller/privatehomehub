//! Browsers that show a code, until somebody has typed it on a device where they are signed in. The two never talk to
//! each other: the hub passes on what the app says, sealed with what follows from the code. See `hub_crypto::approval`.

use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    Json, Router,
    extract::{ConnectInfo, State},
    http::StatusCode,
    routing::post,
};
use hub_protocol::{
    Bytes, ProblemCode, SignedIn as SignedInReply,
    in_browser::{APPROVAL_LASTS, AnswerBrowser, Approval, AskForApproval, FindBrowser, FoundBrowser},
};
use hub_web::{
    ApiError, SignedIn,
    visitors::{Visit, Visitors},
};
use parking_lot::Mutex;
use tokio::{sync::watch, time::timeout};
use uuid::Uuid;

use crate::{
    app::App,
    auth::{CheckedDevice, With, signed_in, slow_down},
    throttle::Throttle,
};

/// How long one question waits for the answer. Connections that say nothing for longer may be cut.
const NEWS: Duration = Duration::from_secs(20);
/// A page that does not ask any more is closed.
const GONE: Duration = Duration::from_secs(60);
/// As many as there can be pages on which nobody has signed in yet, and a few that are on their way out.
const MOST: usize = 100;
const MOST_FROM_ONE_PLACE: usize = 16;

pub fn router() -> Router<App> {
    Router::new().route("/auth/browsers/find", post(find)).route("/auth/browsers/answer", post(answer))
}

/// What a page asks before somebody has signed in there.
pub fn for_strangers() -> Router<App> {
    Router::new().route("/auth/approval", post(wait))
}

type Id = [u8; 32];

pub struct Approvals {
    pages: Mutex<HashMap<Id, Page>>,
    strangers: Visitors,
    /// Somebody at home who tries codes.
    typing: Throttle<Uuid>,
}

impl Default for Approvals {
    fn default() -> Self {
        let strangers = Visitors::new(MOST, MOST_FROM_ONE_PLACE);
        Self { pages: Mutex::default(), strangers, typing: Throttle::new(10, Duration::from_secs(60)) }
    }
}

struct Page {
    device: Arc<CheckedDevice>,
    since: Instant,
    asked: Instant,
    answer: watch::Sender<Option<Answer>>,
    _visit: Visit,
}

#[derive(Clone)]
enum Answer {
    Denied,
    Allowed { signed_in: SignedInReply, account_key: Bytes },
}

impl Page {
    fn is_there(&self) -> bool {
        self.since.elapsed() < APPROVAL_LASTS && self.asked.elapsed() < GONE
    }
}

impl Approvals {
    /// The answer for this page, once there is one. A page asks again and again.
    fn asks(&self, id: Id, device: CheckedDevice, place: IpAddr) -> Result<watch::Receiver<Option<Answer>>, ApiError> {
        let mut pages = self.pages.lock();
        pages.retain(|_, page| page.is_there());
        if let Some(page) = pages.get_mut(&id) {
            if page.device.key() != device.key() {
                return Err(ApiError::bad_request("The code is not valid"));
            }
            page.asked = Instant::now();
            return Ok(page.answer.subscribe());
        }
        let visit = self.strangers.enter(place).ok_or_else(slow_down)?;
        let (now, answer) = (Instant::now(), watch::Sender::new(None));
        let hears = answer.subscribe();
        pages.insert(id, Page { device: device.into(), since: now, asked: now, answer, _visit: visit });
        Ok(hears)
    }

    /// The page that shows this code, if nobody has answered it yet.
    fn find(&self, id: &Id) -> Result<Arc<CheckedDevice>, ApiError> {
        let pages = self.pages.lock();
        let page = pages.get(id).filter(|page| page.is_there() && page.answer.borrow().is_none());
        page.map(|page| page.device.clone()).ok_or_else(|| {
            ApiError::refused("No browser is waiting with this code. Check the code, or get a new one in the browser.")
        })
    }

    fn answer(&self, id: &Id, answer: Answer) {
        if let Some(page) = self.pages.lock().get(id) {
            page.answer.send_replace(Some(answer));
        }
    }

    fn is_done(&self, id: &Id) {
        self.pages.lock().remove(id);
    }
}

fn id(bytes: &Bytes) -> Result<Id, ApiError> {
    bytes.0.as_slice().try_into().map_err(|_| ApiError::bad_request("The code is not valid"))
}

async fn wait(
    State(app): State<App>,
    With(kind): With,
    ConnectInfo(from): ConnectInfo<SocketAddr>,
    Json(body): Json<AskForApproval>,
) -> Result<Json<Approval>, ApiError> {
    let id = id(&body.id)?;
    let mut hears = app.approvals.asks(id, CheckedDevice::new(body.device, kind)?, from.ip())?;
    let answer = match timeout(NEWS, hears.wait_for(Option::is_some)).await {
        Ok(Ok(answer)) => answer.clone(),
        Ok(Err(_)) | Err(_) => None,
    };
    Ok(Json(match answer {
        None => Approval::Waiting,
        Some(answer) => {
            app.approvals.is_done(&id);
            match answer {
                Answer::Denied => Approval::Denied,
                Answer::Allowed { signed_in, account_key } => {
                    Approval::Allowed { signed_in: signed_in.into(), account_key }
                }
            }
        }
    }))
}

async fn find(
    State(app): State<App>,
    me: SignedIn,
    Json(body): Json<FindBrowser>,
) -> Result<Json<FoundBrowser>, ApiError> {
    if !app.approvals.typing.attempt(me.user_id) {
        return Err(slow_down());
    }
    let found = app.approvals.find(&id(&body.id)?)?;
    app.approvals.typing.succeeded(&me.user_id);
    Ok(Json(FoundBrowser { name: found.name.clone() }))
}

async fn answer(
    State(app): State<App>,
    me: SignedIn,
    Json(AnswerBrowser { id: which, account_key }): Json<AnswerBrowser>,
) -> Result<StatusCode, ApiError> {
    let which = id(&which)?;
    let page = app.approvals.find(&which)?;
    let answer = match account_key {
        None => Answer::Denied,
        Some(_) if me.is_assistant => {
            return Err(ApiError::new(ProblemCode::NotAllowed, "Only you can sign in on a browser"));
        }
        Some(account_key) => {
            let token = app.vault.sign_in(me.user_id, page.as_new(), false).await?;
            let Json(signed_in) = signed_in(&app, token).await?;
            Answer::Allowed { signed_in, account_key }
        }
    };
    app.approvals.answer(&which, answer);
    Ok(StatusCode::NO_CONTENT)
}
