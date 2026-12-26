use axum::{
    Json, Router,
    extract::{FromRef, Path, Query, State},
    http::StatusCode,
    routing::{get, post},
};
use hub_home::Asking;
use hub_protocol::{
    notices::Thing,
    to_dos::{JudgeTask, Listed, NewTask, TaskList, TickTask},
};
use hub_web::{ApiError, Body, Gate, SignedIn};
use uuid::Uuid;

use crate::{ToDoError, ToDos};

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    to_dos: ToDos,
}

pub fn router(gate: Gate, to_dos: ToDos) -> Router {
    Router::new()
        .route("/to-dos", get(of).post(add))
        .route("/to-dos/lists", get(lists))
        .route("/to-dos/lists/{id}", get(list))
        .route("/to-dos/{id}", get(task).delete(take_back))
        .route("/to-dos/{id}/tick", post(tick))
        .route("/to-dos/{id}/judge", post(judge))
        .with_state(RouterState { gate, to_dos })
}

impl From<ToDoError> for ApiError {
    fn from(error: ToDoError) -> Self {
        match error {
            ToDoError::NotFound => Self::not_found(),
            ToDoError::Invalid(why) => Self::bad_request(why),
            ToDoError::Home(error) => error.into(),
            ToDoError::Database(error) => error.into(),
        }
    }
}

type Reply<T> = Result<Json<T>, ApiError>;

fn asking(me: &SignedIn) -> Asking {
    Asking { user: me.user_id, person: me.person_id }
}

/// What came of this thing.
async fn of(State(to_dos): State<ToDos>, me: SignedIn, Query(thing): Query<Thing>) -> Reply<Vec<Listed>> {
    Ok(Json(to_dos.of(asking(&me), &thing).await?))
}

async fn lists(State(to_dos): State<ToDos>, me: SignedIn) -> Reply<Vec<TaskList>> {
    Ok(Json(to_dos.lists(asking(&me)).await?))
}

async fn list(State(to_dos): State<ToDos>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<TaskList> {
    let lists = to_dos.lists(asking(&me)).await?;
    Ok(Json(lists.into_iter().find(|list| list.id == id).ok_or(ToDoError::NotFound)?))
}

async fn add(
    State(to_dos): State<ToDos>,
    me: SignedIn,
    Body(new): Body<NewTask>,
) -> Result<(StatusCode, Json<Uuid>), ApiError> {
    Ok((StatusCode::CREATED, Json(to_dos.add(asking(&me), &new).await?)))
}

async fn task(State(to_dos): State<ToDos>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Listed> {
    Ok(Json(to_dos.tasks(asking(&me), &[id]).await?.pop().ok_or(ToDoError::NotFound)?))
}

async fn tick(
    State(to_dos): State<ToDos>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(TickTask { is_done }): Body<TickTask>,
) -> Result<StatusCode, ApiError> {
    let is_there = to_dos.tick(asking(&me), id, is_done).await?;
    if is_there { Ok(StatusCode::NO_CONTENT) } else { Err(ToDoError::NotFound.into()) }
}

async fn judge(
    State(to_dos): State<ToDos>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(JudgeTask { is_wrong }): Body<JudgeTask>,
) -> Result<StatusCode, ApiError> {
    to_dos.judge(asking(&me), id, is_wrong).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn take_back(State(to_dos): State<ToDos>, me: SignedIn, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    let was_there = to_dos.take_back(asking(&me), id).await?;
    if was_there { Ok(StatusCode::NO_CONTENT) } else { Err(ToDoError::NotFound.into()) }
}
