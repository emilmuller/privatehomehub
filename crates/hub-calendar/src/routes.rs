use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, FromRef, Path, Query, State},
    http::{StatusCode, header::CONTENT_TYPE},
    response::IntoResponse,
    routing::{any, delete, get, post, put},
};
use hub_dates::{holidays, time_zone};
use hub_protocol::{
    Location, ProblemCode,
    accounts::{BeginSignIn, FinishSignIn, NewAccount, Registration, Service, SignInPage},
    calendar::*,
};
use hub_web::{Administrator, ApiError, Area, Body, Gate, SignedIn};
use jiff::{Timestamp, civil::Date, tz::TimeZone};
use serde::Deserialize;
use uuid::Uuid;

use crate::{CalendarError, Calendars, Viewer, dav, import, preview, special_days};

/// Years of a busy calendar are a few megabytes.
const LARGEST_FILE: usize = 32 * 1024 * 1024;

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    calendars: Calendars,
}

pub fn router(gate: Gate, calendars: Calendars) -> Router {
    Router::new()
        .route("/calendars", get(all_calendars).post(add_calendar))
        .route("/calendars/{id}", put(change_calendar).delete(delete_calendar))
        .route("/calendars/{id}/share", post(share))
        .route("/calendars/{id}/touch", post(touch))
        .route("/calendars/{id}/export", get(export))
        .route("/calendars/{id}/import", post(import).layer(DefaultBodyLimit::max(LARGEST_FILE)))
        .route("/calendar/look", post(look_into).layer(DefaultBodyLimit::max(LARGEST_FILE)))
        .route("/calendar/bring", post(bring).layer(DefaultBodyLimit::max(LARGEST_FILE)))
        .route("/calendar/agenda", post(agenda))
        .route("/calendar/search", get(search))
        .route("/calendar/events", post(add_event))
        .route("/calendar/events/{id}", get(event).put(change_event))
        .route("/calendar/events/{id}/delete", post(delete_event))
        .route("/calendar/events/{id}/guests/{contact}", get(guest).put(add_guest).delete(remove_guest))
        .route("/calendar/undo/{id}", post(undo))
        .route("/calendar/read", post(read))
        .route("/calendar/preview", post(show_preview))
        .route("/calendar/special-days", get(list_special_days))
        .route("/calendar/providers", get(providers))
        .route("/calendar/find", post(find))
        .route("/calendar/services", get(services))
        .route("/calendar/services/{id}", put(register).delete(unregister))
        .route("/calendar/accounts/begin", post(begin_sign_in))
        .route("/calendar/accounts/finish", post(finish_sign_in))
        .route("/calendar/accounts", get(accounts).post(add_account))
        .route("/calendar/accounts/{id}", delete(remove_account))
        .route("/calendar/accounts/{id}/calendars", post(connect))
        .route("/calendar/countries", get(countries))
        .route("/calendar/places", get(world_places).post(add_world_place))
        .route("/calendar/places/{id}", delete(remove_world_place))
        .route("/people/{id}/birthday", put(set_birthday))
        .with_state(RouterState { gate, calendars })
}

/// What apps from elsewhere can do with calendars.
pub const AREA: Area = Area {
    id: "calendar",
    name: "Calendars",
    about: "Events with their time and place",
    can_write: true,
    path: Some(dav::FRONT),
};

/// For apps from elsewhere.
pub fn outside_router(gate: Gate, calendars: Calendars) -> Router {
    let everything = || any(dav::dav).options(dav::options);
    Router::new()
        .route("/.well-known/caldav", any(dav::well_known))
        .route("/", everything())
        .route(dav::FRONT, everything())
        .route("/calendars", everything())
        .route(dav::HOME, everything())
        .route("/calendars/{*path}", everything())
        .with_state(RouterState { gate, calendars })
}

impl From<CalendarError> for ApiError {
    fn from(error: CalendarError) -> Self {
        match error {
            CalendarError::NotFound => Self::not_found(),
            CalendarError::Conflict => {
                Self::new(ProblemCode::Conflict, "Someone else changed this in the meantime. Please check it again")
            }
            CalendarError::Invalid(reason) => Self::bad_request(reason),
            CalendarError::Date(error) => Self::bad_request(error.to_string()),
            CalendarError::LiveView(_) => Self::internal(error),
            CalendarError::Account(hub_accounts::Error::NotFound) => Self::not_found(),
            CalendarError::Account(hub_accounts::Error::SignIn(words) | hub_accounts::Error::Later(words)) => {
                Self::bad_request(words)
            }
            CalendarError::Account(error) => Self::internal(error),
            CalendarError::Home(error) => error.into(),
            CalendarError::Homes(error) => error.into(),
            CalendarError::Contacts(error) => error.into(),
            CalendarError::Database(error) => error.into(),
        }
    }
}

type Result<T> = std::result::Result<T, ApiError>;

fn viewer(me: &SignedIn) -> Viewer {
    Viewer { user: me.user_id, person: me.person_id }
}

/// Where the person asking is.
#[derive(Deserialize)]
struct Place {
    time_zone: String,
}

impl Place {
    fn zone(&self) -> Result<TimeZone> {
        Ok(time_zone(&self.time_zone).map_err(CalendarError::from)?)
    }
}

async fn all_calendars(State(calendars): State<Calendars>, me: SignedIn) -> Result<Json<Vec<Calendar>>> {
    Ok(Json(calendars.calendars(viewer(&me)).await?))
}

async fn providers(State(calendars): State<Calendars>, me: SignedIn) -> Json<Vec<ProviderAbout>> {
    Json(calendars.providers(viewer(&me)).await)
}

async fn touch(
    State(calendars): State<Calendars>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(touch): Body<TouchProvided>,
) -> Result<StatusCode> {
    calendars.touch(viewer(&me), id, touch).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn add_calendar(
    State(calendars): State<Calendars>,
    me: SignedIn,
    Body(new): Body<NewCalendar>,
) -> Result<(StatusCode, Json<Calendar>)> {
    Ok((StatusCode::CREATED, Json(calendars.add_calendar(viewer(&me), new).await?)))
}

async fn change_calendar(
    State(calendars): State<Calendars>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(edit): Body<EditCalendar>,
) -> Result<Json<Calendar>> {
    Ok(Json(calendars.change_calendar(viewer(&me), id, edit).await?))
}

async fn delete_calendar(State(calendars): State<Calendars>, me: SignedIn, Path(id): Path<Uuid>) -> Result<StatusCode> {
    calendars.delete_calendar(viewer(&me), id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn share(
    State(calendars): State<Calendars>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(share): Body<ShareCalendar>,
) -> Result<Json<Calendar>> {
    Ok(Json(calendars.share(viewer(&me), id, share.audience).await?))
}

async fn find(
    State(calendars): State<Calendars>,
    _: SignedIn,
    Query(place): Query<Place>,
    Body(find): Body<FindCalendar>,
) -> Result<Json<FoundCalendar>> {
    Ok(Json(calendars.find(&find.text, &place.zone()?).await?))
}

async fn services(State(calendars): State<Calendars>, _: SignedIn) -> Json<Vec<Service>> {
    Json(calendars.services())
}

async fn register(
    State(calendars): State<Calendars>,
    _: Administrator,
    Path(service): Path<String>,
    Body(registration): Body<Registration>,
) -> Result<StatusCode> {
    calendars.register(&service, Some(&registration))?;
    Ok(StatusCode::NO_CONTENT)
}

async fn unregister(
    State(calendars): State<Calendars>,
    _: Administrator,
    Path(service): Path<String>,
) -> Result<StatusCode> {
    calendars.register(&service, None)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn begin_sign_in(
    State(calendars): State<Calendars>,
    me: SignedIn,
    Body(wanted): Body<BeginSignIn>,
) -> Result<Json<SignInPage>> {
    Ok(Json(calendars.begin_sign_in(viewer(&me), &wanted)?))
}

async fn finish_sign_in(
    State(calendars): State<Calendars>,
    me: SignedIn,
    Body(finish): Body<FinishSignIn>,
) -> Result<(StatusCode, Json<AccountCalendars>)> {
    Ok((StatusCode::CREATED, Json(calendars.finish_sign_in(viewer(&me), &finish).await?)))
}

async fn accounts(State(calendars): State<Calendars>, me: SignedIn) -> Result<Json<Vec<AccountCalendars>>> {
    Ok(Json(calendars.accounts(viewer(&me)).await?))
}

async fn add_account(
    State(calendars): State<Calendars>,
    me: SignedIn,
    Body(new): Body<NewAccount>,
) -> Result<(StatusCode, Json<AccountCalendars>)> {
    Ok((StatusCode::CREATED, Json(calendars.add_account(viewer(&me), new).await?)))
}

async fn remove_account(State(calendars): State<Calendars>, me: SignedIn, Path(id): Path<Uuid>) -> Result<StatusCode> {
    calendars.remove_account(viewer(&me), id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn connect(
    State(calendars): State<Calendars>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(wanted): Body<ConnectCalendars>,
) -> Result<Json<Vec<Calendar>>> {
    Ok(Json(calendars.connect(viewer(&me), id, wanted).await?))
}

async fn export(
    State(calendars): State<Calendars>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Query(place): Query<Place>,
) -> Result<impl IntoResponse> {
    let file = calendars.export(viewer(&me), id, &place.zone()?).await?;
    Ok(([(CONTENT_TYPE, "text/calendar; charset=utf-8")], file))
}

/// Every calendar program can follow an address like this one. It only reads.
async fn import(
    State(calendars): State<Calendars>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Query(place): Query<Place>,
    file: String,
) -> Result<Json<Imported>> {
    Ok(Json(calendars.import(viewer(&me), id, &file, &place.time_zone).await?))
}

async fn look_into(me: SignedIn, Query(place): Query<Place>, file: String) -> Result<Json<CalendarFile>> {
    Ok(Json(import::look_into(viewer(&me), &file, &place.time_zone)?))
}

#[derive(Deserialize)]
struct Named {
    name: String,
    time_zone: String,
}

async fn bring(
    State(calendars): State<Calendars>,
    me: SignedIn,
    Query(named): Query<Named>,
    file: String,
) -> Result<Json<Imported>> {
    Ok(Json(calendars.bring(viewer(&me), &named.name, &file, &named.time_zone).await?))
}

async fn agenda(
    State(calendars): State<Calendars>,
    me: SignedIn,
    Body(request): Body<AgendaRequest>,
) -> Result<Json<Agenda>> {
    Ok(Json(calendars.agenda(viewer(&me), &request).await?))
}

#[derive(Deserialize)]
struct Search {
    text: String,
}

async fn search(
    State(calendars): State<Calendars>,
    me: SignedIn,
    Query(search): Query<Search>,
) -> Result<Json<Vec<Event>>> {
    Ok(Json(calendars.search(viewer(&me), &search.text).await?))
}

async fn event(State(calendars): State<Calendars>, me: SignedIn, Path(id): Path<Uuid>) -> Result<Json<Event>> {
    Ok(Json(calendars.event(viewer(&me), id).await?))
}

async fn add_event(
    State(calendars): State<Calendars>,
    me: SignedIn,
    Query(place): Query<Place>,
    Body(details): Body<EventDetails>,
) -> Result<(StatusCode, Json<Event>)> {
    let event = calendars.add_event(viewer(&me), details, &place.zone()?).await?;
    Ok((StatusCode::CREATED, Json(event)))
}

async fn change_event(
    State(calendars): State<Calendars>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Query(place): Query<Place>,
    Body(edit): Body<EditEvent>,
) -> Result<Json<Event>> {
    Ok(Json(calendars.change_event(viewer(&me), id, edit, &place.zone()?).await?))
}

async fn delete_event(
    State(calendars): State<Calendars>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Query(place): Query<Place>,
    Body(delete): Body<DeleteEvent>,
) -> Result<StatusCode> {
    calendars.delete_event(viewer(&me), id, delete, &place.zone()?).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn guest(
    State(calendars): State<Calendars>,
    me: SignedIn,
    Path((id, contact)): Path<(Uuid, Uuid)>,
) -> Result<Json<Guest>> {
    Ok(Json(calendars.guest(viewer(&me), id, contact).await?))
}

async fn add_guest(
    State(calendars): State<Calendars>,
    me: SignedIn,
    Path((id, contact)): Path<(Uuid, Uuid)>,
) -> Result<Json<Guest>> {
    Ok(Json(calendars.invite(viewer(&me), id, contact, true).await?))
}

async fn remove_guest(
    State(calendars): State<Calendars>,
    me: SignedIn,
    Path((id, contact)): Path<(Uuid, Uuid)>,
) -> Result<Json<Guest>> {
    Ok(Json(calendars.invite(viewer(&me), id, contact, false).await?))
}

async fn undo(State(calendars): State<Calendars>, me: SignedIn, Path(id): Path<Uuid>) -> Result<StatusCode> {
    calendars.undo(viewer(&me), id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn read(
    State(calendars): State<Calendars>,
    State(gate): State<Gate>,
    me: SignedIn,
    Body(typed): Body<ReadText>,
) -> Result<Json<EventDraft>> {
    Ok(Json(calendars.read(viewer(&me), &typed, &gate.household().await?).await?))
}

async fn show_preview(
    _: SignedIn,
    Query(place): Query<Place>,
    Body(repeat): Body<PreviewRepeat>,
) -> Result<Json<RepeatPreview>> {
    Ok(Json(preview(&repeat, &place.zone()?)?))
}

async fn list_special_days(_: SignedIn, Query(place): Query<Place>) -> Result<Json<Vec<SpecialDay>>> {
    let zone = place.zone()?;
    Ok(Json(special_days(zone.to_datetime(Timestamp::now()).date(), &zone)))
}

async fn world_places(State(calendars): State<Calendars>, me: SignedIn) -> Result<Json<Vec<WorldPlace>>> {
    Ok(Json(calendars.world_places(viewer(&me)).await?))
}

async fn add_world_place(
    State(calendars): State<Calendars>,
    me: SignedIn,
    Body(location): Body<Location>,
) -> Result<StatusCode> {
    calendars.add_world_place(viewer(&me), location).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_world_place(
    State(calendars): State<Calendars>,
    me: SignedIn,
    Path(id): Path<Uuid>,
) -> Result<StatusCode> {
    calendars.remove_world_place(viewer(&me), id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn countries(_: SignedIn) -> Json<Vec<Country>> {
    Json(holidays::countries())
}

async fn set_birthday(
    State(calendars): State<Calendars>,
    me: SignedIn,
    Path(person): Path<Uuid>,
    Body(birthday): Body<Option<Date>>,
) -> Result<StatusCode> {
    calendars.set_birthday(viewer(&me), person, birthday).await?;
    Ok(StatusCode::NO_CONTENT)
}
