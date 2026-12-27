use axum::{
    Json, Router,
    extract::{FromRef, Path, Query, State},
    http::StatusCode,
    routing::{get, post},
};
use hub_home::Doer;
use hub_protocol::{
    Destination,
    changes::DeletedBy,
    notices::Thing,
    papers::{Accept, NewPaper, Page, Paper},
};
use hub_web::{ApiError, Body, Gate, SignedIn};
use uuid::Uuid;

use crate::{Papers, PapersError, Reader};

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    papers: Papers,
}

pub fn router(gate: Gate, papers: Papers) -> Router {
    Router::new()
        .route("/papers", get(all_papers).post(hand_in))
        .route("/papers/place", post(place))
        .route("/papers/at", get(at))
        .route("/papers/{id}", get(paper).delete(delete))
        .route("/papers/{id}/pages", get(pages))
        .route("/papers/{id}/again", post(read_again))
        .route("/papers/{id}/share", post(share))
        .route("/papers/{id}/accept", post(accept))
        .route("/papers/{id}/{proposal}/dismiss", post(dismiss))
        .route("/papers/{id}/{proposal}/take-back", post(take_back))
        .with_state(RouterState { gate, papers })
}

impl From<PapersError> for ApiError {
    fn from(error: PapersError) -> Self {
        match error {
            PapersError::NotFound => Self::not_found(),
            PapersError::Invalid(why) => Self::bad_request(why),
            PapersError::Calendar(error) => error.into(),
            PapersError::Files(error) => error.into(),
            PapersError::ToDo(error) => error.into(),
            PapersError::Contacts(error) => error.into(),
            PapersError::Home(error) => error.into(),
            PapersError::Attachments(error) => error.into(),
            PapersError::Database(error) => error.into(),
        }
    }
}

type Reply<T> = Result<Json<T>, ApiError>;

fn reader(me: &SignedIn) -> Reader {
    Reader { user: me.user_id, person: me.person_id }
}

async fn all_papers(State(papers): State<Papers>, me: SignedIn) -> Reply<Vec<Paper>> {
    Ok(Json(papers.papers(reader(&me)).await?))
}

async fn place(State(papers): State<Papers>, me: SignedIn) -> Reply<Destination> {
    Ok(Json(papers.place(reader(&me)).await?))
}

async fn at(State(papers): State<Papers>, me: SignedIn, Query(place): Query<Thing>) -> Reply<Option<Uuid>> {
    Ok(Json(papers.at(reader(&me), &place).await?))
}

async fn hand_in(
    State(papers): State<Papers>,
    me: SignedIn,
    Body(new): Body<NewPaper>,
) -> Result<(StatusCode, Json<Paper>), ApiError> {
    Ok((StatusCode::CREATED, Json(papers.hand_in(reader(&me), &new.files, new.place).await?)))
}

async fn paper(State(papers): State<Papers>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Paper> {
    Ok(Json(papers.paper(reader(&me), id).await?))
}

async fn pages(State(papers): State<Papers>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Vec<Page>> {
    Ok(Json(papers.pages(reader(&me), id).await?))
}

async fn delete(State(papers): State<Papers>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<DeletedBy> {
    papers.delete(reader(&me), id).await?;
    Ok(Json(DeletedBy { change: Doer::change() }))
}

async fn read_again(State(papers): State<Papers>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Paper> {
    Ok(Json(papers.read_again(reader(&me), id).await?))
}

async fn share(State(papers): State<Papers>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Paper> {
    Ok(Json(papers.share(reader(&me), id).await?))
}

async fn accept(
    State(papers): State<Papers>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(accepted): Body<Vec<Accept>>,
) -> Reply<Paper> {
    Ok(Json(papers.accept(reader(&me), id, accepted).await?))
}

async fn dismiss(State(papers): State<Papers>, me: SignedIn, Path((id, proposal)): Path<(Uuid, Uuid)>) -> Reply<Paper> {
    Ok(Json(papers.dismiss(reader(&me), id, proposal).await?))
}

async fn take_back(
    State(papers): State<Papers>,
    me: SignedIn,
    Path((id, proposal)): Path<(Uuid, Uuid)>,
) -> Reply<Paper> {
    Ok(Json(papers.take_back(reader(&me), id, proposal).await?))
}
