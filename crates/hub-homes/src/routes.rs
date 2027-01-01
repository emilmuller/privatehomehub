//! What apps can ask about other homes.

use axum::{
    Json, Router,
    extract::{FromRef, Path, State},
    http::{
        StatusCode,
        header::{CACHE_CONTROL, CONTENT_TYPE},
    },
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
};
use hub_protocol::{
    ProblemCode,
    homes::{
        ConnectHome, HomeInvitation, InviteHome, LetFind, LinkAddress, MakeLink, OtherHome, ShareWith, Sharing, ShowTo,
    },
};
use hub_vault::SignedInDevice;
use hub_web::{Administrator, ApiError, Body, Gate, SignedIn};
use uuid::Uuid;

use crate::{Homes, HomesError, Viewer};

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    homes: Homes,
}

pub fn router(gate: Gate, homes: Homes) -> Router {
    Router::new()
        .route("/homes", get(list).post(connect))
        .route("/homes/invitations", post(invite))
        .route("/homes/invitations/{id}", delete(take_back))
        .route("/homes/people/{id}/picture", get(picture))
        .route("/homes/{id}", delete(end))
        .route("/homes/{id}/found", put(let_find))
        .route("/homes/{id}/shares/{share}", delete(stop_sharing))
        .route("/homes/received/{id}", put(show_received).delete(hide_received))
        .route("/shares/{area}/{item}", get(sharing))
        .route("/shares/{area}/{item}/audience", put(show_to))
        .route("/shares/{area}/{item}/homes/{home}", put(share).delete(unshare))
        .route("/shares/{area}/{item}/link", get(link).put(make_link).delete(turn_off_link))
        .with_state(RouterState { gate, homes })
}

impl From<HomesError> for ApiError {
    fn from(error: HomesError) -> Self {
        match error {
            HomesError::NotFound => Self::not_found(),
            HomesError::NotAllowed => Self::new(ProblemCode::NotAllowed, "You don't have permission to change this"),
            HomesError::LinkNotValid => Self::new(ProblemCode::LinkNotValid, "This invitation is no longer valid"),
            HomesError::Refused(why) => Self::refused(why),
            HomesError::Vault(error) => error.into(),
            HomesError::Bridge(error) => {
                tracing::debug!(%error, "another home could not be asked");
                Self::refused("The other home isn't responding right now")
            }
            HomesError::NotSupported => Self::refused("The other home's hub doesn't support this"),
            // What they say about it is for them. What it means here, this hub says itself.
            HomesError::Answered(problem) => match problem.code {
                ProblemCode::NotFound => Self::not_found(),
                ProblemCode::NotAllowed => Self::new(ProblemCode::NotAllowed, "The other home doesn't allow this"),
                ProblemCode::Conflict => Self::new(ProblemCode::Conflict, "Someone else changed it in the meantime"),
                _ => Self::refused("The other home couldn't do this"),
            },
            other => Self::internal(other),
        }
    }
}

type Reply<T> = Result<T, ApiError>;

fn viewer(me: &SignedInDevice) -> Viewer {
    Viewer { account: me.user_id, person: me.person_id, is_owner: me.role.is_in_charge() }
}

async fn list(State(homes): State<Homes>, me: SignedIn) -> Reply<Json<hub_protocol::homes::Homes>> {
    Ok(Json(homes.overview(viewer(&me)).await?))
}

async fn invite(
    State(homes): State<Homes>,
    me: Administrator,
    Body(invite): Body<InviteHome>,
) -> Reply<Json<HomeInvitation>> {
    Ok(Json(homes.invite(me.user_id, &invite.find).await?))
}

async fn take_back(State(homes): State<Homes>, _: Administrator, Path(id): Path<Uuid>) -> Reply<StatusCode> {
    homes.take_back(id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn connect(
    State(homes): State<Homes>,
    me: Administrator,
    Body(new): Body<ConnectHome>,
) -> Reply<Json<OtherHome>> {
    Ok(Json(homes.connect(viewer(&me), new).await?))
}

async fn end(State(homes): State<Homes>, _: Administrator, Path(id): Path<Uuid>) -> Reply<StatusCode> {
    homes.end(id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn let_find(
    State(homes): State<Homes>,
    me: SignedIn,
    Path(home): Path<Uuid>,
    Body(find): Body<LetFind>,
) -> Reply<StatusCode> {
    homes.let_find(me.user_id, home, find).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn stop_sharing(
    State(homes): State<Homes>,
    me: SignedIn,
    Path((home, share)): Path<(Uuid, Uuid)>,
) -> Reply<StatusCode> {
    let overview = homes.overview(viewer(&me)).await?;
    let shares = overview.homes.into_iter().find(|other| other.id == home).map(|other| other.shares);
    let share = shares.and_then(|shares| shares.into_iter().find(|other| other.id == share));
    let share = share.ok_or(HomesError::NotFound)?;
    if !share.is_mine {
        return Err(HomesError::NotAllowed.into());
    }
    homes.stop_sharing(home, &share.area, &share.item).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Who sees something, whatever it is.
async fn sharing(
    State(homes): State<Homes>,
    me: SignedIn,
    Path((area, item)): Path<(String, String)>,
) -> Reply<Json<Sharing>> {
    Ok(Json(homes.sharing(me.user_id, &area, &item).await?))
}

async fn show_to(
    State(homes): State<Homes>,
    me: SignedIn,
    Path((area, item)): Path<(String, String)>,
    Body(to): Body<ShowTo>,
) -> Reply<StatusCode> {
    homes.show_to(me.user_id, &area, &item, to.audience).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn share(
    State(homes): State<Homes>,
    me: SignedIn,
    Path((area, item, home)): Path<(String, String, Uuid)>,
    Body(with): Body<ShareWith>,
) -> Reply<StatusCode> {
    homes.share_thing(me.user_id, home, &area, &item, with.access).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn unshare(
    State(homes): State<Homes>,
    me: SignedIn,
    Path((area, item, home)): Path<(String, String, Uuid)>,
) -> Reply<StatusCode> {
    homes.stop_sharing_thing(me.user_id, home, &area, &item).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The link itself, to pass it on.
async fn link(
    State(homes): State<Homes>,
    me: SignedIn,
    Path((area, item)): Path<(String, String)>,
) -> Reply<Json<LinkAddress>> {
    Ok(Json(homes.link_address(me.user_id, &area, &item).await?))
}

async fn make_link(
    State(homes): State<Homes>,
    me: SignedIn,
    Path((area, item)): Path<(String, String)>,
    Body(wish): Body<MakeLink>,
) -> Reply<Json<LinkAddress>> {
    Ok(Json(homes.make_link(me.user_id, &area, &item, wish).await?))
}

async fn turn_off_link(
    State(homes): State<Homes>,
    me: SignedIn,
    Path((area, item)): Path<(String, String)>,
) -> Reply<StatusCode> {
    homes.turn_off_link(me.user_id, &area, &item).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn show_received(State(homes): State<Homes>, _: SignedIn, Path(id): Path<Uuid>) -> Reply<StatusCode> {
    homes.hide(id, false).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn hide_received(State(homes): State<Homes>, _: SignedIn, Path(id): Path<Uuid>) -> Reply<StatusCode> {
    homes.hide(id, true).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn picture(State(homes): State<Homes>, _: SignedIn, Path(person): Path<Uuid>) -> Reply<Response> {
    let picture = homes.picture(person).await?.ok_or(HomesError::NotFound)?;
    Ok(([(CONTENT_TYPE, "image/jpeg"), (CACHE_CONTROL, "no-store")], picture).into_response())
}
