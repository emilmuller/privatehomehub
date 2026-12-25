//! Computers without the app become somebody's here, so that the assistant can work on them. The helper on such a computer
//! asks for that, its owner chooses it in an app and types the code that the computer shows, and from then on it is one of
//! their devices, with no other rights than to do that work. `hub_crypto::arrival` says why the code is enough.

use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use axum::{
    Json, Router,
    extract::{ConnectInfo, Path, State},
    http::StatusCode,
    routing::{delete, get, post},
};
use hub_crypto::secret::new_secret;
use hub_live::To;
use hub_protocol::{
    Bytes, ProblemCode,
    arrival::{
        ARRIVING, Arrival, Arrive, Arrived, ArrivingComputer, ChooseComputer, ChosenComputer, ShowNumber, WaitToArrive,
    },
};
use hub_web::{ApiError, SignedIn};
use tokio::{sync::watch, time::timeout};
use uuid::Uuid;

use crate::{
    app::App,
    auth::{CheckedDevice, slow_down},
    throttle::Throttle,
};

/// Somebody goes from one computer to the other in between.
const PATIENCE: Duration = Duration::from_secs(15 * 60);
/// A helper that does not ask any more is gone.
const GONE: Duration = Duration::from_secs(60);
/// How long one question waits for news. Connections that say nothing for longer may be cut.
const NEWS: Duration = Duration::from_secs(20);
/// How long the computer gets to show its number.
const ANSWERS: Duration = Duration::from_secs(10);
const MOST: usize = 30;

pub fn router() -> Router<App> {
    Router::new()
        .route("/computers/arrive", post(arrive))
        .route("/computers/arrive/{id}", post(wait))
        .route("/computers/arrive/{id}/number", post(show_number))
        .route("/computers/arriving", get(arriving))
        .route("/computers/arriving/{id}", delete(leave))
        .route("/computers/arriving/{id}/choose", post(choose))
        .route("/computers/arriving/{id}/allow", post(allow))
}

/// The computers that wait right now. A hub that starts again has forgotten them, and they come back by themselves.
pub struct Arrivals {
    all: Mutex<HashMap<Uuid, Waiting>>,
    by_place: Throttle<IpAddr>,
}

impl Default for Arrivals {
    fn default() -> Self {
        Self { all: Mutex::default(), by_place: Throttle::new(20, Duration::from_secs(60)) }
    }
}

struct Waiting {
    device: CheckedDevice,
    public_key: Bytes,
    promise: Bytes,
    secret: String,
    /// The account that has chosen it.
    chosen_by: Option<Uuid>,
    /// What it has shown after that.
    number: Option<Bytes>,
    is: watch::Sender<Arrival>,
    since: Instant,
    asked_at: Instant,
}

impl Waiting {
    fn is_there(&self) -> bool {
        self.since.elapsed() < PATIENCE && self.asked_at.elapsed() < GONE
    }
}

impl Arrivals {
    fn lock(&self) -> MutexGuard<'_, HashMap<Uuid, Waiting>> {
        self.all.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the computer itself asks for.
    fn with<T>(&self, id: Uuid, secret: &str, act: impl FnOnce(&mut Waiting) -> T) -> Result<T, ApiError> {
        let mut all = self.lock();
        let waiting = all.get_mut(&id).filter(|waiting| waiting.secret == secret).ok_or_else(ApiError::not_found)?;
        waiting.asked_at = Instant::now();
        Ok(act(waiting))
    }

    /// What the one who has chosen it asks for.
    fn of(&self, id: Uuid, user: Uuid) -> Result<MutexGuard<'_, HashMap<Uuid, Waiting>>, ApiError> {
        let all = self.lock();
        match all.get(&id).is_some_and(|waiting| waiting.chosen_by == Some(user)) {
            true => Ok(all),
            false => Err(ApiError::not_found()),
        }
    }
}

// The computer

async fn arrive(
    State(app): State<App>,
    ConnectInfo(from): ConnectInfo<SocketAddr>,
    Json(body): Json<Arrive>,
) -> Result<Json<Arrived>, ApiError> {
    if !app.arrivals.by_place.attempt(from.ip()) {
        return Err(slow_down());
    }
    let public_key = body.device.public_key.clone();
    let device = CheckedDevice::new(body.device)?;
    let (id, secret, now) = (Uuid::new_v4(), new_secret(), Instant::now());
    {
        let mut all = app.arrivals.lock();
        all.retain(|_, waiting| waiting.is_there());
        if all.len() >= MOST {
            return Err(slow_down());
        }
        let waiting = Waiting {
            device,
            public_key,
            promise: body.promise,
            secret: secret.clone(),
            chosen_by: None,
            number: None,
            is: watch::Sender::new(Arrival::Waiting),
            since: now,
            asked_at: now,
        };
        all.insert(id, waiting);
    }
    app.live.tell(To::Everyone, ARRIVING);
    Ok(Json(Arrived { id, secret }))
}

async fn wait(
    State(app): State<App>,
    Path(id): Path<Uuid>,
    Json(body): Json<WaitToArrive>,
) -> Result<Json<Arrival>, ApiError> {
    let Ok(mut is) = app.arrivals.with(id, &body.secret, |waiting| waiting.is.subscribe()) else {
        return Ok(Json(Arrival::Over));
    };
    let is_new = |is: &Arrival| match is {
        Arrival::Waiting => false,
        Arrival::Chosen { .. } => !body.is_chosen,
        Arrival::Allowed { .. } | Arrival::Over => true,
    };
    // Without news it says how things are, and the computer asks again.
    let _ = timeout(NEWS, is.wait_for(is_new)).await;
    let is = is.borrow().clone();
    if matches!(is, Arrival::Allowed { .. } | Arrival::Over) {
        app.arrivals.lock().remove(&id);
    }
    Ok(Json(is))
}

async fn show_number(
    State(app): State<App>,
    Path(id): Path<Uuid>,
    Json(body): Json<ShowNumber>,
) -> Result<Json<()>, ApiError> {
    let shown = app.arrivals.with(id, &body.secret, |waiting| {
        // Only once, and only after somebody has chosen it.
        let is_time = waiting.chosen_by.is_some() && waiting.number.is_none();
        if is_time {
            waiting.number = Some(body.number);
            waiting.is.send_modify(|_| {});
        }
        is_time
    })?;
    if shown { Ok(Json(())) } else { Err(ApiError::bad_request("Nobody has chosen this computer")) }
}

// The app

async fn arriving(State(app): State<App>, _: SignedIn) -> Json<Vec<ArrivingComputer>> {
    let all = app.arrivals.lock();
    let free = all.iter().filter(|(_, waiting)| waiting.is_there() && waiting.chosen_by.is_none());
    let mut free: Vec<_> = free.collect();
    free.sort_by_key(|(_, waiting)| waiting.since);
    let shown = free.into_iter().map(|(id, waiting)| ArrivingComputer {
        id: *id,
        name: waiting.device.name.clone(),
        platform: waiting.device.platform.clone(),
    });
    Json(shown.collect())
}

async fn choose(
    State(app): State<App>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Json(body): Json<ChooseComputer>,
) -> Result<Json<ChosenComputer>, ApiError> {
    in_person(&me)?;
    let by = app.home.person(me.person_id).await?.map_or_else(|| me.username.clone(), |person| person.name);
    let mut is = {
        let mut all = app.arrivals.lock();
        let waiting = all.get_mut(&id).filter(|waiting| waiting.is_there()).ok_or_else(ApiError::not_found)?;
        if waiting.chosen_by.is_some() {
            return Err(ApiError::refused("Someone else is connecting this computer"));
        }
        waiting.chosen_by = Some(me.user_id);
        waiting.is.send_replace(Arrival::Chosen { by, number: body.number });
        waiting.is.subscribe()
    };
    app.live.tell(To::Everyone, ARRIVING);
    let shown = async {
        loop {
            {
                let all = app.arrivals.of(id, me.user_id)?;
                let waiting = &all[&id];
                if let Some(number) = waiting.number.clone() {
                    let (public_key, promise) = (waiting.public_key.clone(), waiting.promise.clone());
                    return Ok(ChosenComputer { public_key, promise, number });
                }
            }
            is.changed().await.map_err(|_| ApiError::not_found())?;
        }
    };
    match timeout(ANSWERS, shown).await {
        Ok(chosen) => chosen.map(Json),
        Err(_) => {
            over(&app, id, me.user_id)?;
            Err(ApiError::new(ProblemCode::Refused, "This computer doesn't respond. Start the helper there again"))
        }
    }
}

/// The app has compared the code.
async fn allow(State(app): State<App>, me: SignedIn, Path(id): Path<Uuid>) -> Result<Json<()>, ApiError> {
    in_person(&me)?;
    // Taken out for a moment, so that nobody else can do anything with it.
    let waiting = {
        let mut all = app.arrivals.of(id, me.user_id)?;
        all.remove(&id).filter(|waiting| waiting.number.is_some()).ok_or_else(ApiError::not_found)?
    };
    let token = app.vault.sign_in(me.user_id, waiting.device.as_helper()).await?;
    let device = app.vault.device_for_token(&token).await?;
    let device_id = device.ok_or_else(|| ApiError::internal("a computer that was just allowed is missing"))?.device_id;
    let hub = app.hub_info().await?;
    waiting.is.send_replace(Arrival::Allowed { token, device_id, hub });
    // It fetches that.
    app.arrivals.lock().insert(id, waiting);
    app.devices_changed(me.user_id).await?;
    Ok(Json(()))
}

async fn leave(State(app): State<App>, me: SignedIn, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    over(&app, id, me.user_id)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Its number is known now, so it needs a new one before somebody can choose it again.
fn over(app: &App, id: Uuid, user: Uuid) -> Result<(), ApiError> {
    let all = app.arrivals.of(id, user)?;
    if !matches!(*all[&id].is.borrow(), Arrival::Allowed { .. }) {
        all[&id].is.send_replace(Arrival::Over);
    }
    Ok(())
}

/// Which computers the assistant can use is not up to the assistant.
fn in_person(who: &SignedIn) -> Result<(), ApiError> {
    if who.is_assistant { Err(ApiError::refused("Only people can connect a computer")) } else { Ok(()) }
}
