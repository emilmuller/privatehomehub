use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, FromRef, Path, Query, State},
    http::StatusCode,
    routing::{get, put},
};
use hub_homes::{FromHome, Gave, Homes};
<<<<<<< HEAD
use hub_protocol::{ChangeNote, ChangePost, NewNote, NewPost, POSTS, Post, Posts as Page, Wall, changes::DeletedBy};
=======
use hub_protocol::{ChangeNote, ChangePost, List, NewNote, NewPost, POSTS, Post, Posts as Page, Wall};
>>>>>>> origin/main
use hub_talk::Me;
use hub_web::{ApiError, Body, Gate, SignedIn};
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    Posts,
    between::{BATCH, LentPost, Outline},
};

type Reply<T> = Result<Json<T>, ApiError>;

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    posts: Posts,
}

/// What the routes for other homes work with.
#[derive(Clone, FromRef)]
struct BetweenHomesState {
    posts: Posts,
    homes: Homes,
}

pub fn router(gate: Gate, posts: Posts) -> Router {
    Router::new()
        .route("/posts", get(newest).post(write))
        .route("/posts/looked", put(look))
        .route("/posts/{id}", get(post).patch(change).delete(remove))
        .merge(hub_talk::router::<Posts, RouterState>("/posts"))
        .route("/wall", get(wall).post(write_note))
        .route("/wall/removed", get(removed_notes))
        .route("/wall/{id}", put(put_on_wall).patch(change_note).delete(remove_note))
        // A long post in a language with large letters.
        .layer(DefaultBodyLimit::max(256 * 1024))
        .with_state(RouterState { gate, posts })
}

#[derive(Deserialize)]
struct Asked {
    count: Option<u32>,
    /// The last post of the page before.
    before: Option<Uuid>,
}

async fn newest(State(posts): State<Posts>, me: SignedIn, Query(q): Query<Asked>) -> Reply<Page> {
    const COUNT: u32 = 20;
    Ok(Json(posts.newest(&Me::from(&me), q.count.unwrap_or(COUNT), q.before).await?))
}

async fn write(State(posts): State<Posts>, me: SignedIn, Body(new): Body<NewPost>) -> Reply<Post> {
    Ok(Json(posts.write(&Me::from(&me), new).await?))
}

async fn look(State(posts): State<Posts>, me: SignedIn) -> Result<StatusCode, ApiError> {
    posts.look(&Me::from(&me)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn post(State(posts): State<Posts>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Post> {
    Ok(Json(posts.post(&Me::from(&me), id).await?))
}

async fn change(
    State(posts): State<Posts>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(change): Body<ChangePost>,
) -> Reply<Post> {
    Ok(Json(posts.change(&Me::from(&me), id, change).await?))
}

async fn remove(State(posts): State<Posts>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<DeletedBy> {
    Ok(Json(DeletedBy { change: posts.remove(&Me::from(&me), id).await? }))
}

async fn wall(State(posts): State<Posts>, me: SignedIn) -> Reply<Wall> {
    Ok(Json(posts.wall(&Me::from(&me)).await?))
}

async fn write_note(State(posts): State<Posts>, me: SignedIn, Body(new): Body<NewNote>) -> Reply<Post> {
    Ok(Json(posts.write_note(&Me::from(&me), new).await?))
}

async fn removed_notes(State(posts): State<Posts>, me: SignedIn) -> Reply<Vec<Post>> {
    Ok(Json(posts.removed_notes(&Me::from(&me)).await?))
}

async fn put_on_wall(State(posts): State<Posts>, me: SignedIn, Path(id): Path<Uuid>) -> Reply<Post> {
    Ok(Json(posts.put_on_wall(&Me::from(&me), id).await?))
}

async fn change_note(
    State(posts): State<Posts>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(change): Body<ChangeNote>,
) -> Reply<Post> {
    Ok(Json(posts.change_note(&Me::from(&me), id, change).await?))
}

async fn remove_note(State(posts): State<Posts>, me: SignedIn, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    posts.remove_note(&Me::from(&me), id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// What hubs of other homes can ask for under `/v1`. They only see posts that somebody shared with them, and get the
/// photos in them from `hub-files`.
pub fn between_homes(posts: Posts, homes: Homes) -> Router {
    Router::new()
        .route("/posts", get(outlines).post(lent))
        .merge(hub_talk::between_homes::<Posts, BetweenHomesState>(POSTS))
        .with_state(BetweenHomesState { posts, homes })
}

async fn outlines(State(posts): State<Posts>, home: FromHome) -> Reply<List<Outline>> {
    Ok(Json(List::whole(posts.outlines(home.id).await?)))
}

async fn lent(
    State(posts): State<Posts>,
    State(homes): State<Homes>,
    home: FromHome,
    Body(List { items: wanted, .. }): Body<List<Uuid>>,
) -> Reply<List<LentPost>> {
    let lent = posts.lent(home.id, Some(&wanted[..wanted.len().min(BATCH)])).await?;
    for post in &lent {
        homes.gave(home.id, POSTS, &post.id.to_string(), Gave::ItsState);
    }
    Ok(Json(List::whole(lent)))
}
