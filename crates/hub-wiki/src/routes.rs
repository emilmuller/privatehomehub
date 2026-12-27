use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, FromRef, Path, Query, State},
    http::{StatusCode, header::CONTENT_TYPE},
    response::IntoResponse,
    routing::{delete, get, post},
};
use hub_home::Home;
use hub_protocol::{
    Audience,
    screens::{Look, Touch},
    tables::{RowOrigin, TableCard, TableChange, TableChanged, TableRows, TableView},
    wiki::{
        AppliesTo, BringWikiPage, Instruction, NewInstruction, NewWikiMemo, NewWikiSource, SaidIn, SaveWikiPage,
        SavedWikiPage, SettleWiki, WikiCard, WikiEdit, WikiMemo, WikiPage, WikiQuestion, WikiSource, WikiTopic,
    },
};
use hub_web::{ApiError, Body, Gate, SignedIn};
use jiff::{Timestamp, tz::TimeZone};
use serde::Deserialize;
use uuid::Uuid;

use crate::{For, NewMemo, Person, Sight, Visit, Wiki, WikiError, Wikis};

type Result<T> = std::result::Result<T, ApiError>;

/// Memos in one answer.
const AT_ONCE: u32 = 50;

/// Changes of a page.
const MOST_EDITS: u32 = 200;

/// How long the text of a page can be, with some room for the rest.
const LARGEST_CHANGE: usize = 2 * 1024 * 1024;

/// A page from another hub has its files with it, which are a third longer as text.
const LARGEST_PAGE: usize = 32 * 1024 * 1024;

impl From<WikiError> for ApiError {
    fn from(error: WikiError) -> Self {
        match error {
            WikiError::NotFound => Self::not_found(),
            WikiError::Refused(words) => Self::refused(words),
            other => Self::internal(other),
        }
    }
}

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    wikis: Wikis,
    home: Home,
}

pub fn router(gate: Gate, wikis: Wikis, home: Home) -> Router {
    Router::new()
        .route("/wiki", get(cards))
        .route("/wiki/memos", get(memos).post(remember))
        .route("/wiki/memos/posts", get(memos_from_posts))
        .route("/wiki/questions", get(questions))
        .route("/wiki/settle", post(settle))
        .route("/wiki/pages", post(save))
        .route("/wiki/pages/bring", post(bring).layer(DefaultBodyLimit::max(LARGEST_PAGE)))
        .route("/wiki/topics", get(topics))
        .route("/wiki/instructions", get(instructions).post(instruct))
        .route("/wiki/{of}/pages/{id}/instructions/{line}", delete(withdraw))
        .route("/wiki/{of}/pages/{id}", get(page).delete(remove))
        .route("/wiki/{of}/pages/{id}/file", get(file))
        .route("/wiki/{of}/pages/{id}/history", get(history))
        .route("/wiki/{of}/pages/{id}/lines/{line}", post(look))
        .route("/wiki/{of}/pages/{id}/versions/{version}", post(go_back))
        .route("/wiki/{of}/sources", post(add_source))
        .route("/wiki/tables", get(tables))
        .route("/wiki/{of}/table", get(table).post(change_table))
        .route("/wiki/{of}/table/origins", get(origins))
        .route("/wiki/{of}/memos/{id}", delete(forget))
        .route("/wiki/{of}/questions/{id}", post(accept).delete(settle_question))
        .layer(DefaultBodyLimit::max(LARGEST_CHANGE))
        .with_state(RouterState { gate, wikis, home })
}

/// Whoever asks, as someone who writes. Their name goes with what they write, also when they are called something else later.
pub async fn person(home: &Home, me: &SignedIn) -> Result<Person> {
    let known = home.person(me.person_id).await?;
    Ok(Person { id: me.user_id, name: known.map_or_else(|| me.username.clone(), |person| person.name) })
}

async fn cards(State(wikis): State<Wikis>, me: SignedIn) -> Result<Json<Vec<WikiCard>>> {
    let mut cards = Vec::new();
    for wiki in wikis.all_of(me.user_id, me.person_id).await? {
        cards.extend(wiki.cards(Sight::All).await?);
    }
    Ok(Json(cards))
}

#[derive(Deserialize)]
struct Version {
    version: Option<u32>,
    /// What blocks of data show is written in the lines.
    #[serde(default)]
    as_text: bool,
}

async fn page(
    State(wikis): State<Wikis>,
    me: SignedIn,
    Path((of, id)): Path<(Audience, Uuid)>,
    Query(Version { version, as_text }): Query<Version>,
    Query(here): Query<Here>,
) -> Result<Json<WikiPage>> {
    let wiki = wikis.of(of, me.user_id, me.person_id).await?;
    let mut page = wiki.page(id, version, Sight::All).await?;
    if as_text {
        page = wiki.with_blocks_as_text(page).await;
    }
    Ok(Json(here.shown(&wiki, page, &me).await))
}

#[derive(Deserialize)]
struct WhichFile {
    path: String,
}

/// A file that belongs to a page.
async fn file(
    State(wikis): State<Wikis>,
    me: SignedIn,
    Path((of, id)): Path<(Audience, Uuid)>,
    Query(WhichFile { path }): Query<WhichFile>,
) -> Result<impl IntoResponse> {
    let wiki = wikis.of(of, me.user_id, me.person_id).await?;
    Ok(([(CONTENT_TYPE, "application/octet-stream")], wiki.file(id, &path, Sight::All).await?.bytes))
}

/// Where whoever looks is, for times.
#[derive(Deserialize)]
struct Here {
    time_zone: Option<String>,
}

impl Here {
    /// The page with what it shows from the databases between its words.
    async fn shown(self, wiki: &Wiki, page: WikiPage, me: &SignedIn) -> WikiPage {
        wiki.with_values(page, Some(me.person_id), self.time_zone).await
    }
}

/// What the block of data in a line of a page shows, after doing what somebody has pressed there.
async fn look(
    State(wikis): State<Wikis>,
    me: SignedIn,
    Path((of, page, line)): Path<(Audience, Uuid, u32)>,
    Body(touch): Body<Touch>,
) -> Result<Json<Look>> {
    let wiki = wikis.of(of, me.user_id, me.person_id).await?;
    let visit = Visit { page, user: me.user_id, person: me.person_id };
    Ok(Json(wiki.look(visit, line, touch).await?))
}

/// The tables of everybody whose wiki this person reads.
async fn tables(State(wikis): State<Wikis>, me: SignedIn) -> Result<Json<Vec<TableCard>>> {
    let mut cards = Vec::new();
    for wiki in wikis.all_of(me.user_id, me.person_id).await? {
        cards.extend(wiki.tables().await?);
    }
    Ok(Json(cards))
}

/// By its name in the database, which can have any letters.
#[derive(Deserialize)]
struct Named {
    name: String,
}

async fn table(
    State(wikis): State<Wikis>,
    me: SignedIn,
    Path(of): Path<Audience>,
    Query(Named { name }): Query<Named>,
    Query(view): Query<TableView>,
    Query(here): Query<Here>,
) -> Result<Json<TableRows>> {
    let wiki = wikis.of(of, me.user_id, me.person_id).await?;
    Ok(Json(wiki.table(&name, &view, here.time_zone).await?))
}

async fn change_table(
    State(wikis): State<Wikis>,
    me: SignedIn,
    Path(of): Path<Audience>,
    Query(Named { name }): Query<Named>,
    Query(here): Query<Here>,
    Body(change): Body<TableChange>,
) -> Result<Json<TableChanged>> {
    let wiki = wikis.of(of, me.user_id, me.person_id).await?;
    Ok(Json(wiki.change_table(&name, &change, here.time_zone).await?))
}

#[derive(Deserialize)]
struct RowOf {
    name: String,
    /// What tells the row from all others, as a list in JSON.
    key: String,
}

/// Where the values of a row are from.
async fn origins(
    State(wikis): State<Wikis>,
    State(home): State<Home>,
    me: SignedIn,
    Path(of): Path<Audience>,
    Query(RowOf { name, key }): Query<RowOf>,
) -> Result<Json<Vec<RowOrigin>>> {
    let wiki = wikis.of(of, me.user_id, me.person_id).await?;
    let key: Vec<String> = serde_json::from_str(&key).map_err(|_| ApiError::not_found())?;
    Ok(Json(wiki.origins(&name, &key, &home.people().await?).await?))
}

async fn save(
    State(wikis): State<Wikis>,
    State(home): State<Home>,
    me: SignedIn,
    Query(here): Query<Here>,
    Body(change): Body<SaveWikiPage>,
) -> Result<Json<SavedWikiPage>> {
    let wiki = wikis.of(change.of, me.user_id, me.person_id).await?;
    let SavedWikiPage { page, both } = wiki.save(&person(&home, &me).await?, &change).await?;
    Ok(Json(SavedWikiPage { page: here.shown(&wiki, page, &me).await, both }))
}

/// A page from another hub.
async fn bring(
    State(wikis): State<Wikis>,
    State(home): State<Home>,
    me: SignedIn,
    Query(here): Query<Here>,
    Body(what): Body<BringWikiPage>,
) -> Result<Json<SavedWikiPage>> {
    let wiki = wikis.of(what.page.of, me.user_id, me.person_id).await?;
    let SavedWikiPage { page, both } = wiki.bring_along(&person(&home, &me).await?, what).await?;
    Ok(Json(SavedWikiPage { page: here.shown(&wiki, page, &me).await, both }))
}

/// What this person can give instructions for, besides everything.
async fn topics(State(wikis): State<Wikis>, me: SignedIn) -> Json<Vec<WikiTopic>> {
    Json(wikis.topics(me.user_id, me.person_id).await)
}

#[derive(Deserialize)]
struct About {
    of: Audience,
    applies_to: AppliesTo,
}

/// The page with the instructions for something, if there is one.
async fn instructions(
    State(wikis): State<Wikis>,
    me: SignedIn,
    Query(About { of, applies_to }): Query<About>,
) -> Result<Json<Option<WikiPage>>> {
    let wiki = wikis.of(of, me.user_id, me.person_id).await?;
    Ok(Json(match wiki.page_about(&applies_to, Sight::All).await {
        Err(WikiError::NotFound) => None,
        page => Some(page?),
    }))
}

async fn instruct(
    State(wikis): State<Wikis>,
    State(home): State<Home>,
    me: SignedIn,
    Body(NewInstruction { of, applies_to, text }): Body<NewInstruction>,
) -> Result<Json<Instruction>> {
    let wiki = wikis.of(of, me.user_id, me.person_id).await?;
    Ok(Json(wiki.instruct(&person(&home, &me).await?, &applies_to, &text).await?))
}

async fn withdraw(
    State(wikis): State<Wikis>,
    State(home): State<Home>,
    me: SignedIn,
    Path((of, page, line)): Path<(Audience, Uuid, u32)>,
) -> Result<StatusCode> {
    let wiki = wikis.of(of, me.user_id, me.person_id).await?;
    wiki.withdraw(&person(&home, &me).await?, Instruction { page, line }).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// For the next change of a page, which names it by its id.
async fn add_source(
    State(wikis): State<Wikis>,
    me: SignedIn,
    Path(of): Path<Audience>,
    Body(new): Body<NewWikiSource>,
) -> Result<Json<WikiSource>> {
    Ok(Json(wikis.of(of, me.user_id, me.person_id).await?.add_source(&new).await?))
}

async fn remove(
    State(wikis): State<Wikis>,
    State(home): State<Home>,
    me: SignedIn,
    Path((of, id)): Path<(Audience, Uuid)>,
) -> Result<StatusCode> {
    wikis.of(of, me.user_id, me.person_id).await?.remove_page(&person(&home, &me).await?, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn history(
    State(wikis): State<Wikis>,
    me: SignedIn,
    Path((of, id)): Path<(Audience, Uuid)>,
) -> Result<Json<Vec<WikiEdit>>> {
    Ok(Json(wikis.of(of, me.user_id, me.person_id).await?.history(id, MOST_EDITS, Sight::All).await?))
}

async fn go_back(
    State(wikis): State<Wikis>,
    State(home): State<Home>,
    me: SignedIn,
    Path((of, id, version)): Path<(Audience, Uuid, u32)>,
    Query(here): Query<Here>,
) -> Result<Json<WikiPage>> {
    let wiki = wikis.of(of, me.user_id, me.person_id).await?;
    let page = wiki.go_back(&person(&home, &me).await?, id, version).await?;
    Ok(Json(here.shown(&wiki, page, &me).await))
}

async fn settle(
    State(wikis): State<Wikis>,
    State(home): State<Home>,
    me: SignedIn,
    Query(here): Query<Here>,
    Body(SettleWiki { of, page, right, wrong }): Body<SettleWiki>,
) -> Result<Json<WikiPage>> {
    let wiki = wikis.of(of, me.user_id, me.person_id).await?;
    let page = wiki.settle(&person(&home, &me).await?, page, right, wrong).await?;
    Ok(Json(here.shown(&wiki, page, &me).await))
}

#[derive(Deserialize)]
struct Memos {
    /// All that this person may read when left out.
    of: Option<Audience>,
    /// Only what this person has said and others see.
    #[serde(default)]
    shared: bool,
    /// The last one that is known already.
    before: Option<Uuid>,
}

async fn memos(
    State(wikis): State<Wikis>,
    me: SignedIn,
    Query(Memos { of, shared, before }): Query<Memos>,
) -> Result<Json<Vec<WikiMemo>>> {
    Ok(Json(match of {
        Some(of) => wikis.of(of, me.user_id, me.person_id).await?.memos(AT_ONCE, before).await?,
        None => wikis.memos((me.user_id, me.person_id), shared, AT_ONCE, before).await?,
    }))
}

/// What is kept from posts and notes that everyone at home sees, for whoever shows them. That is as many as anybody scrolls
/// through.
async fn memos_from_posts(State(wikis): State<Wikis>, _: SignedIn) -> Result<Json<Vec<WikiMemo>>> {
    const MOST: u32 = 500;
    Ok(Json(wikis.home().memos_from(SaidIn::Post, MOST).await?))
}

/// Whoever writes it says so, which is all the evidence there is.
async fn remember(
    State(wikis): State<Wikis>,
    State(home): State<Home>,
    me: SignedIn,
    Body(NewWikiMemo { of, text }): Body<NewWikiMemo>,
) -> Result<Json<WikiMemo>> {
    let Person { id, name } = person(&home, &me).await?;
    let zone = home.time_zone().await?.and_then(|zone| TimeZone::get(&zone).ok()).unwrap_or(TimeZone::UTC);
    let memo = NewMemo {
        quote: text.clone(),
        text,
        by: Some(id),
        by_name: name,
        at: Timestamp::now(),
        origin: None,
        also_from: Vec::new(),
        outside: false,
    };
    let whose = wikis.whose(of, id, me.person_id)?;
    let kept = wikis.remember(memo, &[For { whose, private: false }], &zone).await?;
    Ok(Json(wikis.of(of, id, me.person_id).await?.memo(kept.id).await?.ok_or(WikiError::NotFound)?))
}

async fn forget(
    State(wikis): State<Wikis>,
    me: SignedIn,
    Path((of, id)): Path<(Audience, Uuid)>,
) -> Result<StatusCode> {
    let wiki = wikis.of(of, me.user_id, me.person_id).await?;
    wikis.forget_here(me.user_id, &wiki, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn questions(State(wikis): State<Wikis>, me: SignedIn) -> Result<Json<Vec<WikiQuestion>>> {
    let mut questions = Vec::new();
    for wiki in wikis.all_of(me.user_id, me.person_id).await? {
        questions.extend(wiki.questions(Sight::All).await?);
    }
    Ok(Json(questions))
}

/// Yes to an instruction that the hub suggests.
async fn accept(
    State(wikis): State<Wikis>,
    State(home): State<Home>,
    me: SignedIn,
    Path((of, id)): Path<(Audience, Uuid)>,
) -> Result<Json<Instruction>> {
    let who = person(&home, &me).await?;
    Ok(Json(wikis.of(of, me.user_id, me.person_id).await?.accept(&who, id).await?))
}

async fn settle_question(
    State(wikis): State<Wikis>,
    me: SignedIn,
    Path((of, id)): Path<(Audience, Uuid)>,
) -> Result<StatusCode> {
    wikis.of(of, me.user_id, me.person_id).await?.settle_question(id).await?;
    Ok(StatusCode::NO_CONTENT)
}
