//! What hubs of other homes can ask this one. Features add their own routes with [`between_homes`].

use std::{collections::HashMap, time::Duration};

use axum::{
    Extension, Json, Router,
    extract::{DefaultBodyLimit, FromRef, FromRequest, FromRequestParts, Path, Request, State},
    http::{StatusCode, header::CONTENT_TYPE, request::Parts},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use hub_bridge::{Caller, Place};
use hub_home::Doer;
use hub_protocol::{
    HubKey, List, ProblemCode, clean_name,
    homes::{Feature, OnlyOne, PEOPLE, Software},
    known::{all_known, is_name, known},
};
use hub_web::{ApiError, Body};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::time::Instant;
use uuid::Uuid;

use crate::{Gave, Homes, Outsider, sharing::Gift};

/// A home that is connected with this one, and whose hub has proven who it is. Every route for other homes takes this,
/// and asks [`Homes::given`] before it gives anything away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FromHome {
    pub id: Uuid,
    pub key: HubKey,
    pub name: String,
}

impl<S: Send + Sync> FromRequestParts<S> for FromHome
where
    Homes: FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        let caller = parts.extensions.get::<Caller>().map(|caller| caller.0);
        let home = caller.and_then(|key| Homes::from_ref(state).known(key));
        let home = home.ok_or_else(|| ApiError::new(ProblemCode::NotAllowed, "These homes aren't connected"))?;
        // Nobody here knows more than that.
        Doer::elsewhere(&home.name).is_it();
        Ok(home)
    }
}

/// Goes along with a request of a browser that has shown a link. Only `hub-links` says so, and only to routes that nobody
/// else gets to.
#[derive(Debug, Clone, Copy)]
pub struct WithLink(pub Uuid);

/// For routes that answer both.
impl<S: Send + Sync> FromRequestParts<S> for Outsider
where
    Homes: FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        match parts.extensions.get::<WithLink>() {
            Some(WithLink(link)) => Ok(Self::Link(*link)),
            None => Ok(Self::Home(FromHome::from_request_parts(parts, state).await?.id)),
        }
    }
}

/// What another home says about itself or its things, in the body of a request. What this version does not know of it is
/// left out. What a home wants done is [`Body`] instead: half of a wish can be another wish.
pub struct Told<T>(pub T);

impl<T: DeserializeOwned, S: Send + Sync> FromRequest<S> for Told<T> {
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, ApiError> {
        let Body(told) = Body::from_request(request, state).await?;
        known(told).map(|(told, _)| Self(told)).map_err(|error| ApiError::bad_request(error.to_string()))
    }
}

/// What a hub says about itself. Whether it is true shows only once somebody asks it for something.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct About {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub software: Option<Software>,
    /// What it can do with other homes.
    #[serde(deserialize_with = "all_known")]
    pub features: Vec<Feature>,
}

impl About {
    pub fn has(&self, feature: &str) -> bool {
        self.features.iter().any(|one| one.name == feature)
    }

    /// Nothing from another home is believed without a look at it, and people see this.
    pub(crate) fn checked(self) -> Self {
        /// More would only be there to fill the screen.
        const MOST: usize = 200;
        let words = |text: Option<String>, longest: usize| {
            text.map(|text| text.trim().chars().filter(|c| !c.is_control() || *c == '\n').take(longest).collect())
                .filter(|text: &String| !text.is_empty())
        };
        let source = |text: Option<String>| words(text, 500).filter(|address| address.starts_with("https://"));
        let software = self.software.and_then(|Software { name, version, source: from }| {
            let version = words(Some(version), 40).unwrap_or_default();
            Some(Software { name: clean_name(&name).ok()?, version, source: source(from) })
        });
        let known = self.features.into_iter().filter(|feature| is_name(&feature.name)).take(MOST);
        let features = known.map(|feature| Feature {
            name: feature.name,
            title: feature.title.and_then(|title| clean_name(&title).ok()),
            about: words(feature.about, 4000),
            source: source(feature.source),
        });
        Self { software, features: features.collect() }
    }

    /// What only `here` has, and what only this one has. Nothing if this one has not said anything yet.
    pub(crate) fn compared_with(&self, here: &Self) -> OnlyOne {
        if *self == Self::default() {
            return OnlyOne::default();
        }
        let only = |one: &Self, other: &Self| {
            one.features.iter().filter(|feature| !other.has(&feature.name)).cloned().collect()
        };
        OnlyOne { here: only(here, self), there: only(self, here) }
    }
}

/// How a home introduces itself. Each of the two does whenever they are connected again, and hears the same from the
/// other one.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Card {
    pub name: String,
    pub place: Place,
    #[serde(default)]
    pub hub: About,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Meet {
    pub secret: String,
    pub card: Card,
}

/// Somebody who can be found here, as other homes hear of them.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Resident {
    pub id: Uuid,
    pub account: Option<Uuid>,
    pub name: String,
    pub picture: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Changes {
    pub topics: Vec<String>,
}

/// How much each hub may ask for. A home with a lot to do never notices it, and one that keeps asking waits longer and
/// longer until it is only as fast as this. It is a wait and not a refusal, so nobody has to know what to do about it, and
/// the number of requests that can wait is limited by the connection.
#[derive(Default)]
pub(crate) struct Paces(Mutex<HashMap<HubKey, Instant>>);

impl Paces {
    /// What one request costs: so many of them a second can go on forever.
    const EACH: Duration = Duration::from_millis(5);
    /// What somebody can ask for at once who has been quiet for a while.
    const AT_ONCE: Duration = Duration::from_secs(10);

    pub(crate) async fn keep(&self, hub: HubKey, cost: usize) {
        let now = Instant::now();
        let paid = {
            let mut all = self.0.lock();
            // Whoever has paid for everything is like somebody who never came.
            all.retain(|_, paid| *paid > now);
            let paid = all.entry(hub).or_insert(now);
            *paid += Self::EACH.saturating_mul(u32::try_from(cost).unwrap_or(u32::MAX));
            *paid
        };
        if let Some(early) = paid.checked_duration_since(now + Self::AT_ONCE) {
            tokio::time::sleep(early).await;
        }
    }
}

async fn in_turn(State(homes): State<Homes>, request: Request, next: Next) -> Response {
    if let Some(Caller(hub)) = request.extensions().get() {
        homes.paces().keep(*hub, 1).await;
    }
    next.run(request).await
}

/// Everything that other homes can ask for. `features` are the routes that features open for them. Whatever else a hub
/// asks for is something that this one does not know, which is not the same as something that is not there.
pub fn between_homes(homes: Homes, features: Router) -> Router {
    let own = Router::new()
        .route("/meet", post(meet))
        .route("/ready", post(ready))
        .route("/card", post(card))
        .route("/changed", post(changed))
        .route("/goodbye", post(goodbye))
        .route("/shared", get(shared))
        .route("/people", get(people))
        .route("/people/{id}/picture", get(picture))
        .layer(DefaultBodyLimit::max(64 * 1024))
        .with_state(homes.clone());
    Router::new()
        .nest("/v1", own.merge(features).method_not_allowed_fallback(async || ApiError::not_supported()))
        .fallback(async || ApiError::not_supported())
        .layer(middleware::from_fn_with_state(homes, in_turn))
}

/// Somebody shows an invitation. This is the only thing that a hub can do that is not connected.
async fn meet(
    State(homes): State<Homes>,
    Extension(Caller(hub)): Extension<Caller>,
    Told(meet): Told<Meet>,
) -> Result<Json<Card>, ApiError> {
    Ok(Json(homes.met(hub, meet).await?))
}

/// The other hub has our card, and answers from now on.
async fn ready(State(homes): State<Homes>, home: FromHome) -> StatusCode {
    tokio::spawn(homes.came(home.key));
    StatusCode::NO_CONTENT
}

async fn card(State(homes): State<Homes>, home: FromHome, Told(card): Told<Card>) -> Result<Json<Card>, ApiError> {
    homes.introduced(&home, card).await?;
    Ok(Json(homes.my_card().await?))
}

async fn changed(State(homes): State<Homes>, home: FromHome, Told(changes): Told<Changes>) -> StatusCode {
    // Everybody who listens looks at each of them.
    homes.paces().keep(home.key, changes.topics.len()).await;
    homes.heard(&home, changes.topics);
    StatusCode::NO_CONTENT
}

async fn goodbye(State(homes): State<Homes>, home: FromHome) -> Result<StatusCode, ApiError> {
    homes.ended_there(home.key).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn shared(State(homes): State<Homes>, home: FromHome) -> Result<Json<List<Gift>>, ApiError> {
    Ok(Json(List::whole(homes.gifts(home.id).await?)))
}

async fn people(State(homes): State<Homes>, home: FromHome) -> Result<Json<List<Resident>>, ApiError> {
    let residents = homes.residents(home.id).await?;
    for resident in &residents {
        homes.gave(Outsider::Home(home.id), PEOPLE, &resident.id.to_string(), Gave::ItsState);
    }
    Ok(Json(List::whole(residents)))
}

async fn picture(State(homes): State<Homes>, home: FromHome, Path(id): Path<Uuid>) -> Result<Response, ApiError> {
    if !homes.may(home.id, PEOPLE, &id.to_string()).await? {
        return Err(ApiError::not_found());
    }
    let picture = homes.vault().picture(id).await?.ok_or_else(ApiError::not_found)?;
    Ok(([(CONTENT_TYPE, "image/jpeg")], picture).into_response())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn what_a_hub_says_about_itself_is_checked() {
        let long = "a".repeat(9000);
        let (about, is_whole) = known::<About>(json!({
            "software": { "name": " Anna's hub ", "version": "1.2\u{7}", "source": "javascript:alert(1)", "mood": 1 },
            "features": [
                { "name": "photos", "since": "2026" },
                { "name": "io.github.anna.recipes", "title": "Recipes", "about": long, "source": "https://a.example" },
                { "name": "No Name" },
                "chats",
            ],
        }))
        .unwrap();
        assert!(is_whole);
        let about = about.checked();
        let software = about.software.clone().unwrap();
        assert_eq!((software.name.as_str(), software.version.as_str(), software.source), ("Anna's hub", "1.2", None));
        let names: Vec<&str> = about.features.iter().map(Feature::title).collect();
        assert_eq!(names, ["photos", "Recipes"]);
        assert_eq!(about.features[1].about.as_ref().unwrap().len(), 4000);

        let here = About { software: None, features: ["photos", "chats"].map(Feature::known).into() };
        let only = about.compared_with(&here);
        assert_eq!((only.here[0].title(), only.there[0].title()), ("chats", "Recipes"));
        assert_eq!(About::default().compared_with(&here), OnlyOne::default());
    }

    #[tokio::test(start_paused = true)]
    async fn who_asks_too_much_waits() {
        let paces = Paces::default();
        let (busy, quiet) = (HubKey([1; 32]), HubKey([2; 32]));
        let begin = Instant::now();
        for _ in 0..2000 {
            paces.keep(busy, 1).await;
        }
        assert_eq!(begin.elapsed(), Duration::ZERO);
        for _ in 0..400 {
            paces.keep(busy, 1).await;
        }
        let took = begin.elapsed();
        assert!((1900..=2100).contains(&took.as_millis()), "{took:?}");
        paces.keep(quiet, 100).await;
        assert_eq!(begin.elapsed(), took);
        // After a break it is like the first time.
        tokio::time::advance(Duration::from_secs(20)).await;
        let begin = Instant::now();
        paces.keep(busy, 2000).await;
        assert_eq!(begin.elapsed(), Duration::ZERO);
    }
}
