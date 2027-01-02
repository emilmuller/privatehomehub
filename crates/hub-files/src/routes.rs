use std::ops::Range;

use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::{DefaultBodyLimit, FromRef, FromRequestParts, Path, Query, State, rejection::JsonRejection},
    http::{
        HeaderMap, HeaderValue, StatusCode,
        header::{ACCEPT_RANGES, CACHE_CONTROL, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, RANGE},
        request::Parts,
    },
    response::{IntoResponse, Response},
    routing::{get, patch, post, put},
};
use hub_blobs::ByteStream;
use hub_homes::{FromHome, Homes, Outsider};
use hub_protocol::{
    Album, Audience, Bytes, ChangeFile, ContactInPhotos, Deed, Destination, Edit, Face, File, FileDetails, FolderPlace,
    Found, HomePhotos, InPhotos, KeepPhoto, KeepsOrder, List, Location, MapArea, NewAlbum, NewFolder, NewTag,
    NewUpload, PhotoFacts, PhotoSort, Photos, PhotosApart, PhotosThere, PreviewSize, Rename, Seen, Tag, Tree,
    UploadState, WallPhoto, background::Background, changes::DeletedBy, homes::ALBUMS,
};
use hub_web::{ApiError, Gate, SignedIn};
use jiff::{Timestamp, civil::Date};
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    Files, FilesError, Viewer,
    elsewhere::{Lent, LentPhoto, Want},
    lending::{LentChange, LentFolder, LentUpload},
    programs,
};

type Reply<T> = Result<Json<T>, ApiError>;
type Sent<T> = Result<Json<T>, JsonRejection>;

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    files: Files,
}

/// What the routes for other homes work with.
#[derive(Clone, FromRef)]
struct BetweenHomesState {
    files: Files,
    homes: Homes,
}

/// Everything under `/v1` that has to do with files.
pub fn router(gate: Gate, files: Files) -> Router {
    let sending = Router::new()
        .route("/uploads/{id}", get(upload_state).patch(receive).delete(cancel_upload))
        // As large as it takes. What was announced is the limit.
        .layer(DefaultBodyLimit::disable());
    Router::new()
        .route("/files", get(list))
        .route("/files/{id}", get(file).patch(change).delete(move_to_trash))
        .route("/files/recent", get(recent))
        .route("/files/tree", get(tree))
        .route("/files/{id}/copy", post(copy))
        .route("/files/{id}/content", get(content))
        .route("/files/{id}/motion", get(motion))
        .route("/files/{id}/preview/{size}", get(preview))
        .route("/files/{id}/for-program", get(for_program))
        .route("/files/{id}/pages", get(pages))
        .route("/files/{id}/pages/{page}", get(page))
        .route("/files/{id}/page-that-says", get(page_that_says))
        .route("/files/{id}/details", get(details))
        .route("/files/{id}/versions/{version}/restore", post(restore_version))
        .route("/files/{id}/edit", put(edit))
        .route("/files/{id}/tags", get(tags).post(add_tag))
        .route("/files/{id}/tags/{tag}", axum::routing::delete(remove_tag))
        .route("/files/{id}/faces", get(faces))
        .route("/photos/people", get(people_in_photos))
        .route("/photos/contacts", get(contacts_in_photos))
        .route("/people/{id}/face", put(recognise).delete(forget_face))
        .route("/folders", get(folders).post(create_folder).put(folder_called))
        .route("/photos", get(photos))
        .route("/photos/wall", get(wall))
        .route("/photos/map", get(photos_on_map))
        .route("/photos/map/all", get(photos_from))
        .route("/photos/facts", put(set_facts))
        .route("/photos/towns", get(find_towns))
        .route("/photos/apart", get(count_apart))
        .route("/photos/apart/{sort}", get(set_apart))
        .route("/photos/order", get(deeds))
        .route("/photos/order/spaces", get(orders).put(set_orders))
        .route("/photos/order/waiting/{space}", post(show_waiting))
        .route("/photos/order/{id}", put(do_again).delete(undo))
        .route("/photos/order/{id}/copies", axum::routing::delete(clear_copies))
        .route("/files/{id}/sort", put(sort_by_hand))
        .route("/files/{id}/alike", get(alike).put(choose_best).delete(stand_alone))
        .route("/background", get(background).put(choose_background))
        .route("/photos/day", get(photos_of_the_day))
        .route("/photos/home", get(home_photos).put(keep_on_home))
        .route("/photos/home/never/{id}", put(never_on_home).delete(allow_on_home))
        .route("/search", get(search))
        .route("/people/{id}/photos", get(photos_of))
        .route("/trash", get(trash))
        .route("/trash/{id}", axum::routing::delete(erase))
        .route("/trash/{id}/restore", post(bring_back))
        .route("/uploads", post(begin_upload))
        .route("/uploads/{id}/finish", post(finish_upload))
        .route("/albums", get(albums).post(create_album))
        .route("/albums/{id}", get(album).patch(rename_album).delete(delete_album))
        .route("/albums/{id}/files/{file}", put(add_to_album).delete(remove_from_album))
        .route("/albums/{id}/cover/{file}", put(choose_cover))
        .merge(hub_talk::router::<Files, RouterState>("/files"))
        .layer(DefaultBodyLimit::max(64 * 1024))
        .merge(sending)
        .with_state(RouterState { gate, files })
}

/// The person asking, and the files service. Every handler takes this, so none can forget to ask who it is.
struct As(Files, Viewer);

impl<S: Send + Sync> FromRequestParts<S> for As
where
    Files: FromRef<S>,
    Gate: FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        let device = SignedIn::from_request_parts(parts, state).await?;
        let files = Files::from_ref(state);
        let viewer = files.viewer(device.user_id, device.person_id, device.role.is_in_charge()).await?;
        Ok(Self(files, viewer))
    }
}

#[derive(Deserialize)]
struct ListQuery {
    space: Audience,
    parent: Option<Uuid>,
    #[serde(default)]
    after: i64,
}

async fn list(As(files, me): As, Query(q): Query<ListQuery>) -> Reply<Vec<File>> {
    Ok(Json(files.list(&me, q.space, q.parent, q.after).await?))
}

async fn folders(As(files, me): As) -> Reply<Vec<FolderPlace>> {
    Ok(Json(files.folders(&me).await?))
}

async fn recent(As(files, me): As) -> Reply<Vec<File>> {
    Ok(Json(files.recent(&me).await?))
}

#[derive(Deserialize)]
struct TreeQuery {
    since: Option<String>,
}

async fn tree(As(files, me): As, Query(q): Query<TreeQuery>) -> Reply<Tree> {
    Ok(Json(files.tree(&me, q.since.as_deref()).await?))
}

async fn copy(As(files, me): As, Path(id): Path<Uuid>, body: Sent<Destination>) -> Reply<File> {
    Ok(Json(files.copy_beside(&me, id, body?.0).await?))
}

async fn file(As(files, me): As, Path(id): Path<Uuid>) -> Reply<File> {
    Ok(Json(files.file(&me, id).await?))
}

async fn edit(As(files, me): As, Path(id): Path<Uuid>, body: Sent<Edit>) -> Reply<File> {
    Ok(Json(files.edit(&me, id, body?.0).await?))
}

async fn set_facts(As(files, me): As, body: Sent<Vec<PhotoFacts>>) -> Reply<Vec<PhotoFacts>> {
    Ok(Json(files.set_facts(&me, body?.0).await?))
}

#[derive(Deserialize)]
struct TownQuery {
    #[serde(default)]
    q: String,
    near: Option<Timestamp>,
}

async fn find_towns(As(files, me): As, Query(q): Query<TownQuery>) -> Reply<Vec<Location>> {
    Ok(Json(files.find_towns(&me, &q.q, q.near).await?))
}

async fn restore_version(As(files, me): As, Path((id, version)): Path<(Uuid, Uuid)>) -> Reply<File> {
    Ok(Json(files.restore_version(&me, id, version).await?))
}

async fn details(As(files, me): As, Path(id): Path<Uuid>) -> Reply<FileDetails> {
    Ok(Json(files.details(&me, id).await?))
}

async fn change(As(files, me): As, Path(id): Path<Uuid>, body: Sent<ChangeFile>) -> Reply<File> {
    Ok(Json(files.change(&me, id, body?.0).await?))
}

#[derive(Deserialize)]
struct TrashQuery {
    things: Option<u64>,
    latest: Option<u64>,
    /// See [`hub_protocol::ChangeFile::whole`].
    #[serde(default)]
    whole: bool,
}

async fn move_to_trash(
    As(files, me): As,
    Path(id): Path<Uuid>,
    Query(q): Query<TrashQuery>,
) -> Result<StatusCode, ApiError> {
    let seen = q.things.zip(q.latest).map(|(things, latest)| Seen { things, latest });
    files.move_to_trash(&me, id, seen, q.whole).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn create_folder(As(files, me): As, body: Sent<NewFolder>) -> Reply<File> {
    Ok(Json(files.create_folder(&me, body?.0).await?))
}

async fn folder_called(As(files, me): As, body: Sent<NewFolder>) -> Reply<File> {
    Ok(Json(files.folder_called(&me, body?.0).await?))
}

#[derive(Deserialize)]
struct PhotosQuery {
    space: Option<Audience>,
    before: Option<Timestamp>,
    before_id: Option<Uuid>,
}

async fn photos(As(files, me): As, Query(q): Query<PhotosQuery>) -> Reply<Vec<File>> {
    Ok(Json(files.photos(&me, q.space, q.before.zip(q.before_id)).await?))
}

#[derive(Deserialize)]
struct WallQuery {
    since: Option<String>,
    newest: Option<u32>,
}

async fn wall(As(files, me): As, Query(q): Query<WallQuery>) -> Reply<Photos> {
    Ok(Json(files.wall(&me, q.since.as_deref(), q.newest).await?))
}

async fn photos_from(As(files, me): As, Query(area): Query<MapArea>) -> Reply<Vec<WallPhoto>> {
    Ok(Json(files.photos_from(&me, area).await?))
}

async fn photos_on_map(As(files, me): As, Query(area): Query<MapArea>) -> Reply<Vec<PhotosThere>> {
    Ok(Json(files.photos_on_map(&me, area).await?))
}

#[derive(Deserialize)]
struct DayQuery {
    /// Where the person is. The hub may be somewhere else.
    today: Date,
}

async fn background(As(files, me): As) -> Reply<Background> {
    Ok(Json(files.background(&me).await?))
}

async fn choose_background(As(files, me): As, body: Sent<Background>) -> Result<StatusCode, ApiError> {
    files.choose_background(&me, body?.0).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct PhotosOfTheDay {
    today: Date,
    kept: Option<Uuid>,
}

async fn photos_of_the_day(As(files, me): As, Query(q): Query<PhotosOfTheDay>) -> Reply<HomePhotos> {
    Ok(Json(files.photos_of_the_day(&me, q.kept, q.today).await?))
}

async fn home_photos(As(files, me): As, Query(q): Query<DayQuery>) -> Reply<HomePhotos> {
    Ok(Json(files.home_photos(&me, q.today).await?))
}

async fn keep_on_home(As(files, me): As, body: Sent<KeepPhoto>) -> Result<StatusCode, ApiError> {
    files.keep_on_home(&me, body?.photo).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn never_on_home(As(files, me): As, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    files.never_on_home(&me, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn allow_on_home(As(files, me): As, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    files.allow_on_home(&me, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct AfterQuery {
    #[serde(default)]
    after: i64,
}

async fn photos_of(As(files, me): As, Path(person): Path<Uuid>, Query(q): Query<AfterQuery>) -> Reply<Vec<File>> {
    Ok(Json(files.photos_of(&me, person, q.after).await?))
}

#[derive(Deserialize)]
struct SearchQuery {
    space: Option<Audience>,
    text: String,
    photos: Option<bool>,
}

async fn search(As(files, me): As, Query(q): Query<SearchQuery>) -> Reply<Found> {
    Ok(Json(files.search(&me, q.space, &q.text, q.photos).await?))
}

async fn trash(As(files, me): As) -> Reply<Vec<File>> {
    Ok(Json(files.trash(&me).await?))
}

async fn bring_back(As(files, me): As, Path(id): Path<Uuid>) -> Reply<File> {
    Ok(Json(files.bring_back(&me, id).await?))
}

async fn erase(As(files, me): As, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    files.erase(&me, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

// Uploads

async fn begin_upload(As(files, me): As, body: Sent<NewUpload>) -> Reply<UploadState> {
    Ok(Json(files.begin_upload(&me, body?.0).await?))
}

async fn upload_state(As(files, me): As, Path(id): Path<Uuid>) -> Reply<UploadState> {
    Ok(Json(UploadState::Send { upload: id, offset: files.upload_offset(&me, id).await? }))
}

#[derive(Deserialize)]
struct OffsetQuery {
    offset: u64,
}

async fn receive(
    As(files, me): As,
    Path(id): Path<Uuid>,
    Query(q): Query<OffsetQuery>,
    body: Body,
) -> Reply<UploadState> {
    let offset = files.receive(&me, id, q.offset, body.into_data_stream()).await?;
    Ok(Json(UploadState::Send { upload: id, offset }))
}

async fn finish_upload(As(files, me): As, Path(id): Path<Uuid>) -> Reply<File> {
    // Runs to the end even if the app hangs up while a long video is being sealed.
    let finishing = tokio::spawn(async move { files.finish_upload(&me, id).await });
    Ok(Json(finishing.await.map_err(ApiError::internal)??))
}

async fn cancel_upload(As(files, me): As, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    files.cancel_upload(&me, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

// Content

#[derive(Deserialize)]
struct ContentQuery {
    of: Option<Bytes>,
}

async fn content(
    As(files, me): As,
    Path(id): Path<Uuid>,
    Query(q): Query<ContentQuery>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let file = files.file(&me, id).await?;
    if file.home.is_some() {
        return Ok(files.fetch(id, Want::Content, &headers).await?);
    }
    let of = q.of.as_ref().map(AsRef::as_ref);
    send(&file.mime, 0..file.size, &headers, |range| files.content(&me, id, range, of)).await
}

async fn motion(As(files, me): As, Path(id): Path<Uuid>, headers: HeaderMap) -> Result<Response, ApiError> {
    let motion = match files.motion(&me, id).await {
        Err(FilesError::NotFound) => return Ok(files.fetch(id, Want::Motion, &headers).await?),
        motion => motion?,
    };
    send(&motion.mime, motion.within, &headers, |range| files.content(&me, motion.item, range, None)).await
}

/// Sends what is `within` the content of a file, or the range of it that was asked for.
async fn send<F>(
    kind: &str,
    within: Range<u64>,
    headers: &HeaderMap,
    read: impl FnOnce(Range<u64>) -> F,
) -> Result<Response, ApiError>
where
    F: Future<Output = crate::Result<ByteStream>>,
{
    let size = within.end - within.start;
    let asked = headers.get(RANGE).and_then(|range| range.to_str().ok());
    let range = match asked.map(|range| parse_range(range, size)) {
        Some(Asked::Part(range)) => Some(range),
        Some(Asked::Outside) => {
            let all = HeaderValue::from_str(&format!("bytes */{size}")).map_err(ApiError::internal)?;
            return Ok((StatusCode::RANGE_NOT_SATISFIABLE, [(CONTENT_RANGE, all)]).into_response());
        }
        Some(Asked::Everything) | None => None,
    };
    let sent = range.clone().unwrap_or(0..size);
    let body = read(within.start + sent.start..within.start + sent.end).await?;

    let mut response = Body::from_stream(body).into_response();
    let headers = response.headers_mut();
    headers.insert(CONTENT_TYPE, mime(kind));
    headers.insert(CONTENT_LENGTH, (sent.end - sent.start).into());
    headers.insert(ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("private, no-cache"));
    if range.is_some() {
        let part = format!("bytes {}-{}/{size}", sent.start, sent.end - 1);
        headers.insert(CONTENT_RANGE, HeaderValue::from_str(&part).map_err(ApiError::internal)?);
        *response.status_mut() = StatusCode::PARTIAL_CONTENT;
    }
    Ok(response)
}

fn mime(text: &str) -> HeaderValue {
    HeaderValue::from_str(text).unwrap_or(HeaderValue::from_static("application/octet-stream"))
}

#[derive(Debug, PartialEq)]
enum Asked {
    Everything,
    Part(Range<u64>),
    Outside,
}

/// Understands one range. Anything unusual gets the whole file, as the standard allows.
fn parse_range(text: &str, size: u64) -> Asked {
    let Some((from, to)) = text.strip_prefix("bytes=").and_then(|range| range.split_once('-')) else {
        return Asked::Everything;
    };
    let range = match (from.trim().parse::<u64>(), to.trim().parse::<u64>()) {
        (Ok(from), Ok(to)) if from <= to => from..to.saturating_add(1).min(size),
        (Ok(from), Err(_)) if to.trim().is_empty() => from..size,
        (Err(_), Ok(last)) if from.trim().is_empty() => size.saturating_sub(last)..size,
        _ => return Asked::Everything,
    };
    if range.start < range.end { Asked::Part(range) } else { Asked::Outside }
}

async fn preview(As(files, me): As, Path((id, size)): Path<(Uuid, PreviewSize)>) -> Result<Response, ApiError> {
    match files.preview(&me, id, size).await {
        Err(FilesError::NotFound) => Ok(files.preview_elsewhere(id, size).await?),
        body => Ok(picture(body?)),
    }
}

/// What a program of the AI gets of it, which runs on the device of whoever asks.
async fn for_program(As(files, me): As, Path(id): Path<Uuid>) -> Result<Response, ApiError> {
    let file = files.file(&me, id).await?;
    if file.home.is_none() {
        return Ok(files.for_program(&me, id).await?.into_response());
    }
    if programs::gets_a_preview(&file) {
        return Ok(files.preview_elsewhere(id, PreviewSize::Large).await?);
    }
    if file.size > programs::LARGEST {
        return Err(ApiError::bad_request("It is too large for a program"));
    }
    Ok(files.fetch(id, Want::Content, &HeaderMap::new()).await?)
}

impl Files {
    /// What a TV or a speaker at home gets of it: a photo as every screen understands it, and a video or music as it is, or
    /// the part of it that `headers` ask for.
    pub async fn for_tv(&self, me: &Viewer, id: Uuid, headers: &HeaderMap) -> Result<Response, ApiError> {
        const LARGEST: usize = 64 * 1024 * 1024;
        let file = self.file(me, id).await?;
        if file.is_picture() {
            let photo = match file.home {
                Some(_) => self.preview_elsewhere(id, PreviewSize::Screen).await?.into_body(),
                None => Body::from_stream(self.preview(me, id, PreviewSize::Screen).await?),
            };
            // Many TVs show nothing before they know how large it is.
            return Ok(jpeg(to_bytes(photo, LARGEST).await.map_err(ApiError::internal)?));
        }
        if file.home.is_some() {
            return Ok(self.fetch(id, Want::Content, headers).await?);
        }
        // What an iPhone films is the same with another name, and TVs only know this one.
        let kind = if file.mime == "video/quicktime" { "video/mp4" } else { &file.mime };
        send(kind, 0..file.size, headers, |range| self.content(me, id, range, None)).await
    }
}

/// How large each page of a PDF is.
async fn pages(As(files, me): As, Path(id): Path<Uuid>) -> Result<Json<Vec<(u32, u32)>>, ApiError> {
    Ok(Json(files.pages(&me, id).await?))
}

#[derive(Deserialize)]
struct SomeWords {
    words: String,
}

async fn page_that_says(
    As(files, me): As,
    Path(id): Path<Uuid>,
    Query(SomeWords { words }): Query<SomeWords>,
) -> Result<Json<Option<u32>>, ApiError> {
    Ok(Json(files.page_that_says(&me, id, &words).await?))
}

async fn page(As(files, me): As, Path((id, page)): Path<(Uuid, u32)>) -> Result<Response, ApiError> {
    /// Sharp enough for a whole window.
    const SIDE: u32 = 2000;
    Ok(jpeg(files.page(&me, id, page, SIDE).await?))
}

pub(crate) fn picture(body: ByteStream) -> Response {
    jpeg(Body::from_stream(body))
}

fn jpeg(body: impl Into<Body>) -> Response {
    let headers = [
        (CONTENT_TYPE, HeaderValue::from_static("image/jpeg")),
        (CACHE_CONTROL, HeaderValue::from_static("private, max-age=86400")),
    ];
    (headers, body.into()).into_response()
}

// For other homes

/// What hubs of other homes can ask for under `/v1`. They only ever see albums, folders, files and other sets that
/// somebody shared with them. Each of these is a `thing`, and everything else is something in it.
pub fn between_homes(files: Files, homes: Homes) -> Router {
    Router::new()
        .route("/albums", get(lent))
        .route("/lent/{thing}/folders", post(lent_folder))
        .route("/lent/{thing}/files/{file}", patch(lent_change).delete(lent_remove))
        .merge(to_look_at())
        .merge(hub_talk::between_homes::<Files, BetweenHomesState>(ALBUMS))
        .layer(DefaultBodyLimit::max(64 * 1024))
        // As large as it takes. What was announced is the limit.
        .route("/lent/{thing}/files", post(lent_upload).layer(DefaultBodyLimit::disable()))
        .with_state(BetweenHomesState { files, homes })
}

/// What a browser with a link can ask for. It gets to one album, folder or file, and only looks at it.
pub fn for_links(files: Files, homes: Homes) -> Router {
    to_look_at().with_state(BetweenHomesState { files, homes })
}

fn to_look_at() -> Router<BetweenHomesState> {
    Router::new()
        .route("/lent/{thing}", get(lent_photos))
        .route("/lent/{thing}/files/{file}", get(lent_file))
        .route("/lent/{thing}/files/{file}/inside", get(lent_inside))
        .route("/lent/{thing}/files/{file}/content", get(lent_content))
        .route("/lent/{thing}/files/{file}/motion", get(lent_motion))
        .route("/lent/{thing}/files/{file}/preview/{size}", get(lent_preview))
}

async fn lent(State(files): State<Files>, home: FromHome) -> Reply<List<Lent>> {
    Ok(Json(List::whole(files.lent(home.id).await?)))
}

async fn lent_photos(
    State(files): State<Files>,
    who: Outsider,
    Path(album): Path<Uuid>,
    Query(q): Query<AfterQuery>,
) -> Reply<List<LentPhoto>> {
    Ok(Json(files.lent_photos(who, album, q.after).await?))
}

async fn lent_file(
    State(files): State<Files>,
    who: Outsider,
    Path((thing, id)): Path<(Uuid, Uuid)>,
) -> Reply<LentPhoto> {
    let (guest, item) = files.lent_file(who, thing, id).await?;
    Ok(Json(LentPhoto::new(item, &guest.viewer)))
}

async fn lent_inside(
    State(files): State<Files>,
    who: Outsider,
    Path((thing, folder)): Path<(Uuid, Uuid)>,
    Query(q): Query<AfterQuery>,
) -> Reply<List<LentPhoto>> {
    Ok(Json(files.lent_inside(who, thing, folder, q.after).await?))
}

async fn lent_change(
    State(files): State<Files>,
    home: FromHome,
    Path((thing, id)): Path<(Uuid, Uuid)>,
    body: Sent<LentChange>,
) -> Reply<LentPhoto> {
    Ok(Json(files.lent_change(home.id, thing, id, body?.0).await?))
}

async fn lent_remove(
    State(files): State<Files>,
    home: FromHome,
    Path((thing, id)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    files.lent_remove(home.id, thing, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn lent_folder(
    State(files): State<Files>,
    home: FromHome,
    Path(thing): Path<Uuid>,
    body: Sent<LentFolder>,
) -> Reply<LentPhoto> {
    Ok(Json(files.lent_folder(home.id, thing, body?.0).await?))
}

#[derive(Deserialize)]
struct UploadQuery {
    /// A [`LentUpload`] as JSON.
    about: String,
}

async fn lent_upload(
    State(files): State<Files>,
    home: FromHome,
    Path(thing): Path<Uuid>,
    Query(q): Query<UploadQuery>,
    body: Body,
) -> Reply<LentPhoto> {
    let about: LentUpload = serde_json::from_str(&q.about).map_err(|error| ApiError::bad_request(error.to_string()))?;
    Ok(Json(files.lent_upload(&home, thing, about, body.into_data_stream()).await?))
}

async fn lent_content(
    State(files): State<Files>,
    who: Outsider,
    Path((thing, id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let (guest, item) = files.lent_content(who, thing, id).await?;
    let is_picture = matches!(item.kind.as_str(), "photo" | "video");
    let size = item.len.unwrap_or_default() as u64;
    send(&item.mime, 0..size, &headers, async |range| match is_picture {
        true => files.unplaced(&guest.viewer, id, range).await,
        false => files.content(&guest.viewer, id, range, None).await,
    })
    .await
}

async fn lent_motion(
    State(files): State<Files>,
    who: Outsider,
    Path((thing, id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let (guest, _) = files.lent_content(who, thing, id).await?;
    let motion = files.motion(&guest.viewer, id).await?;
    send(&motion.mime, motion.within, &headers, |range| files.unplaced(&guest.viewer, motion.item, range)).await
}

async fn lent_preview(
    State(files): State<Files>,
    who: Outsider,
    Path((thing, id, size)): Path<(Uuid, Uuid, PreviewSize)>,
) -> Result<Response, ApiError> {
    let (guest, _) = files.lent_content(who, thing, id).await?;
    Ok(picture(files.preview(&guest.viewer, id, size).await?))
}

// Albums and tags

async fn albums(As(files, me): As) -> Reply<Vec<Album>> {
    let mut albums = files.albums(&me).await?;
    albums.extend(files.albums_elsewhere().await?);
    Ok(Json(albums))
}

async fn create_album(As(files, me): As, body: Sent<NewAlbum>) -> Reply<Album> {
    Ok(Json(files.create_album(&me, body?.0).await?))
}

async fn album(As(files, me): As, Path(id): Path<Uuid>, Query(q): Query<AfterQuery>) -> Reply<Vec<File>> {
    Ok(Json(files.album(&me, id, q.after).await?))
}

async fn rename_album(As(files, me): As, Path(id): Path<Uuid>, body: Sent<Rename>) -> Result<StatusCode, ApiError> {
    files.rename_album(&me, id, &body?.name).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn set_apart(As(files, me): As, Path(sort): Path<PhotoSort>) -> Reply<Vec<WallPhoto>> {
    Ok(Json(files.set_apart(&me, sort).await?))
}

async fn count_apart(As(files, me): As) -> Reply<PhotosApart> {
    Ok(Json(files.count_apart(&me).await?))
}

async fn alike(As(files, me): As, Path(id): Path<Uuid>) -> Reply<Vec<WallPhoto>> {
    Ok(Json(files.alike(&me, id).await?))
}

async fn choose_best(As(files, me): As, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    files.choose_best(&me, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn stand_alone(As(files, me): As, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    files.stand_alone(&me, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn sort_by_hand(
    As(files, me): As,
    Path(id): Path<Uuid>,
    body: Sent<Option<PhotoSort>>,
) -> Result<StatusCode, ApiError> {
    files.sort_by_hand(&me, id, body?.0).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn deeds(As(files, me): As) -> Reply<Vec<Deed>> {
    Ok(Json(files.deeds(&me).await?))
}

async fn undo(As(files, me): As, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    files.undo_deed(&me, id, true).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn clear_copies(As(files, me): As, Path(id): Path<Uuid>) -> Reply<Vec<Uuid>> {
    Ok(Json(files.clear_copies(&me, id).await?))
}

async fn do_again(As(files, me): As, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    files.undo_deed(&me, id, false).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn orders(As(files, me): As) -> Reply<Vec<KeepsOrder>> {
    Ok(Json(files.orders(&me).await?))
}

async fn set_orders(As(files, me): As, body: Sent<KeepsOrder>) -> Result<StatusCode, ApiError> {
    let KeepsOrder { space, on, .. } = body?.0;
    files.set_orders(&me, space, on).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn show_waiting(As(files, me): As, Path(space): Path<Audience>) -> Result<StatusCode, ApiError> {
    files.show_waiting(&me, space).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn choose_cover(As(files, me): As, Path((album, file)): Path<(Uuid, Uuid)>) -> Result<StatusCode, ApiError> {
    files.choose_cover(&me, album, file).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_album(As(files, me): As, Path(id): Path<Uuid>) -> Reply<Option<DeletedBy>> {
    let change = files.delete_album(&me, id).await?;
    Ok(Json(change.map(|change| DeletedBy { change })))
}

async fn add_to_album(As(files, me): As, Path((album, file)): Path<(Uuid, Uuid)>) -> Result<StatusCode, ApiError> {
    files.add_to_album(&me, album, file).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_from_album(As(files, me): As, Path((album, file)): Path<(Uuid, Uuid)>) -> Result<StatusCode, ApiError> {
    files.remove_from_album(&me, album, file).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn tags(As(files, me): As, Path(id): Path<Uuid>) -> Reply<Vec<Tag>> {
    Ok(Json(files.tags(&me, id).await?))
}

async fn add_tag(As(files, me): As, Path(id): Path<Uuid>, body: Sent<NewTag>) -> Reply<Tag> {
    Ok(Json(files.add_tag(&me, id, body?.0).await?))
}

async fn remove_tag(As(files, me): As, Path((id, tag)): Path<(Uuid, Uuid)>) -> Result<StatusCode, ApiError> {
    files.remove_tag(&me, id, tag).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn faces(As(files, me): As, Path(id): Path<Uuid>) -> Reply<Vec<Face>> {
    Ok(Json(files.faces(&me, id).await?))
}

async fn contacts_in_photos(As(files, me): As) -> Reply<Vec<ContactInPhotos>> {
    Ok(Json(files.contacts_in_photos(&me).await?))
}

async fn people_in_photos(As(files, me): As) -> Reply<Vec<InPhotos>> {
    Ok(Json(files.people_in_photos(&me).await?))
}

async fn recognise(As(files, me): As, Path(person): Path<Uuid>) -> Result<StatusCode, ApiError> {
    files.recognise(&me, person, true).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn forget_face(As(files, me): As, Path(person): Path<Uuid>) -> Result<StatusCode, ApiError> {
    files.recognise(&me, person, false).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        assert_eq!(parse_range("bytes=0-99", 1000), Asked::Part(0..100));
        assert_eq!(parse_range("bytes=900-", 1000), Asked::Part(900..1000));
        assert_eq!(parse_range("bytes=-100", 1000), Asked::Part(900..1000));
        assert_eq!(parse_range("bytes=500-5000", 1000), Asked::Part(500..1000));
        assert_eq!(parse_range("bytes=1000-", 1000), Asked::Outside);
        assert_eq!(parse_range("bytes=0-", 0), Asked::Outside);
        assert_eq!(parse_range("bytes=5-1", 1000), Asked::Everything);
        assert_eq!(parse_range("bytes=0-1,5-6", 1000), Asked::Everything);
        assert_eq!(parse_range("lines=1-2", 1000), Asked::Everything);
    }
}
