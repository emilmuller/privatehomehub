//! CalDAV (RFC 4791), which lets people use the calendar program they like best: Apple Calendar, Thunderbird, DAVx⁵
//! on Android, Outlook with an add-in and many more. What they change there is changed here, and the other way around.

use axum::{
    body::Bytes,
    extract::State,
    http::{
        HeaderMap, HeaderValue, Method, StatusCode, Uri,
        header::{ALLOW, CONTENT_TYPE, ETAG},
    },
    response::{IntoResponse, Redirect, Response},
};
use hub_dav::{
    APPLE, Answers, CALDAV, CALENDAR_SERVER, DAV, Element, Wanted, encode, looks_inside, may_overwrite, path_of,
    refusal,
    roxmltree::{Document, Node},
    tag,
};
use hub_protocol::calendar::Calendar;
use hub_web::{ApiError, OutsideApp};
use jiff::{Timestamp, civil::DateTime, tz::TimeZone};
use uuid::Uuid;

use crate::{
    CalendarError, Calendars, Viewer,
    items::{Item, Shelf},
    routes::AREA,
};

type Result<T> = std::result::Result<T, ApiError>;

/// The one address people have to know. Opened in a browser it is a file with everything, and programs that speak
/// CalDAV find the rest from there.
pub const FRONT: &str = "/calendar.ics";
/// All calendars are in here.
pub const HOME: &str = "/calendars/";
/// The person.
const ME: &str = "/calendars/me/";

const METHODS: &str = "OPTIONS, GET, HEAD, PUT, DELETE, PROPFIND, PROPPATCH, REPORT";
const FILE_TYPE: &str = "text/calendar; charset=utf-8";
const LARGEST_EVENT: usize = 1024 * 1024;

/// What an address leads to.
enum Place {
    /// Only the name of the server, which is what many people type.
    Root,
    Front,
    Me,
    Home,
    Calendar(Uuid),
    Item(Uuid, String),
}

impl Place {
    fn at(path: &str) -> Option<Self> {
        match path {
            "/" => return Some(Self::Root),
            FRONT => return Some(Self::Front),
            _ => {}
        }
        let inside = path.strip_prefix(HOME.trim_end_matches('/'))?.trim_matches('/');
        Some(match inside.split_once('/') {
            None if inside.is_empty() => Self::Home,
            None if inside == "me" => Self::Me,
            None => Self::Calendar(inside.parse().ok()?),
            Some((calendar, name)) => Self::Item(calendar.parse().ok()?, name.to_owned()),
        })
    }
}

/// Programs look here first when they only know the name of the server (RFC 6764).
pub async fn well_known() -> impl IntoResponse {
    // The older code, because programs with a few years on them do not follow the newer one.
    (StatusCode::MOVED_PERMANENTLY, [("location", HOME)])
}

/// What can be done here, which is no secret.
pub async fn options() -> impl IntoResponse {
    [("dav", HeaderValue::from_static("1, 3, calendar-access")), ("allow", HeaderValue::from_static(METHODS))]
}

pub async fn dav(
    State(calendars): State<Calendars>,
    app: OutsideApp,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response> {
    let me = app.may(AREA.read())?;
    let can_write = app.may(AREA.write()).is_ok();
    let place = path_of(uri.path()).and_then(|path| Place::at(&path)).ok_or_else(ApiError::not_found)?;
    if matches!(method.as_str(), "PUT" | "DELETE" | "PROPPATCH") {
        app.may(AREA.write())?;
    }
    let shelf = calendars.shelf(Viewer { user: me.user_id, person: me.person_id }, me.private).await?;
    Desk { shelf, can_write }.answer(place, &method, &headers, &body).await
}

/// One calendar or something in it, for those who can only see that one.
pub(crate) struct Inside(Place);

pub(crate) fn one_calendar(path: &str) -> Option<(Uuid, Inside)> {
    let place = Place::at(&path_of(path)?)?;
    match &place {
        Place::Calendar(calendar) | Place::Item(calendar, _) => Some((*calendar, Inside(place))),
        _ => None,
    }
}

/// Answers another home. The shelf has nothing on it but what they may see.
pub(crate) async fn lent(
    shelf: Shelf<'_>,
    can_write: bool,
    Inside(place): Inside,
    method: &Method,
    headers: &HeaderMap,
    body: &[u8],
) -> Result<Response> {
    let allowed: &[&str] = if can_write { &["PUT", "DELETE"] } else { &[] };
    if !["GET", "HEAD", "PROPFIND", "REPORT"].iter().chain(allowed).any(|allowed| method == *allowed) {
        return Ok(refusal(StatusCode::FORBIDDEN, Element::new(DAV, "need-privileges")));
    }
    Desk { shelf, can_write }.answer(place, method, headers, body).await
}

struct Desk<'a> {
    shelf: Shelf<'a>,
    can_write: bool,
}

impl Desk<'_> {
    async fn answer(&self, place: Place, method: &Method, headers: &HeaderMap, body: &[u8]) -> Result<Response> {
        let text = || std::str::from_utf8(body).map_err(|_| ApiError::bad_request("This is not text"));
        match method.as_str() {
            "GET" | "HEAD" => self.get(place).await,
            "PROPFIND" => self.find(place, looks_inside(headers), text()?).await,
            "REPORT" => self.report(place, looks_inside(headers), text()?).await,
            "PUT" => self.put(place, headers, text()?).await,
            "DELETE" => self.delete(place, headers).await,
            "PROPPATCH" => self.restyle(place, text()?).await,
            _ => Ok((StatusCode::METHOD_NOT_ALLOWED, [(ALLOW, METHODS)]).into_response()),
        }
    }

    async fn get(&self, place: Place) -> Result<Response> {
        match place {
            Place::Item(calendar, name) => {
                let calendar = self.shelf.calendar(calendar).await?;
                let item = self.shelf.item(&calendar, &name).await?.ok_or_else(ApiError::not_found)?;
                Ok(([(CONTENT_TYPE, FILE_TYPE.to_owned()), (ETAG, item.tag())], self.shelf.file(&item)?)
                    .into_response())
            }
            Place::Calendar(calendar) => {
                let calendar = self.shelf.calendar(calendar).await?;
                Ok(([(CONTENT_TYPE, FILE_TYPE)], self.shelf.whole_file(&calendar).await?).into_response())
            }
            Place::Front => Ok(([(CONTENT_TYPE, FILE_TYPE)], self.shelf.everything().await?).into_response()),
            Place::Root => Err(ApiError::not_found()),
            // Somebody opened it in a browser.
            Place::Home | Place::Me => Ok(Redirect::temporary(FRONT).into_response()),
        }
    }

    async fn find(&self, place: Place, inside: bool, body: &str) -> Result<Response> {
        let request = (!body.trim().is_empty()).then(|| read_xml(body)).transpose()?;
        let wanted = Wanted::read(request.as_ref().map(Document::root_element));
        let mut answers = Answers::default();
        match place {
            Place::Root => answers.add("/", &wanted, self.about_home()),
            Place::Front => answers.add(FRONT, &wanted, self.about_home()),
            Place::Me => answers.add(ME, &wanted, self.about_me()),
            Place::Home => {
                answers.add(HOME, &wanted, self.about_home());
                if inside {
                    for calendar in self.shelf.calendars().await? {
                        answers.add(&address(&calendar), &wanted, self.about_calendar(&calendar, &wanted).await?);
                    }
                }
            }
            Place::Calendar(calendar) => {
                let calendar = self.shelf.calendar(calendar).await?;
                answers.add(&address(&calendar), &wanted, self.about_calendar(&calendar, &wanted).await?);
                if inside {
                    for item in self.shelf.items(&calendar).await? {
                        self.add_item(&mut answers, &calendar, &item, &wanted)?;
                    }
                }
            }
            Place::Item(calendar, name) => {
                let calendar = self.shelf.calendar(calendar).await?;
                let item = self.shelf.item(&calendar, &name).await?.ok_or_else(ApiError::not_found)?;
                self.add_item(&mut answers, &calendar, &item, &wanted)?;
            }
        }
        Ok(answers.into_response())
    }

    async fn report(&self, place: Place, inside: bool, body: &str) -> Result<Response> {
        let request = read_xml(body)?;
        let request = request.root_element();
        let wanted = Wanted::read(Some(request));
        let calendars = match place {
            Place::Calendar(calendar) | Place::Item(calendar, _) => vec![self.shelf.calendar(calendar).await?],
            Place::Home if inside => self.shelf.calendars().await?,
            _ => vec![],
        };
        let mut answers = Answers::default();
        if request.has_tag_name((CALDAV, "calendar-multiget")) {
            let addresses: Vec<&str> = request
                .children()
                .filter(|node| node.has_tag_name((DAV, "href")))
                .filter_map(|node| node.text())
                .collect();
            let places: Vec<_> = addresses.iter().map(|href| path_of(href).and_then(|path| Place::at(&path))).collect();
            let mut found = vec![false; places.len()];
            for calendar in &calendars {
                for item in self.shelf.items(calendar).await? {
                    let is_it = |place: &Option<Place>| matches!(place, Some(Place::Item(id, name)) if *id == calendar.id && *name == item.name);
                    if let Some(index) = places.iter().position(is_it) {
                        found[index] = true;
                        self.add_item(&mut answers, calendar, &item, &wanted)?;
                    }
                }
            }
            for (href, _) in addresses.iter().zip(found).filter(|(_, found)| !found) {
                answers.add_status(href.trim(), StatusCode::NOT_FOUND);
            }
            return Ok(answers.into_response());
        }
        if request.has_tag_name((CALDAV, "calendar-query")) {
            let filter = request.children().find(|node| node.has_tag_name((CALDAV, "filter")));
            let filter = filter.and_then(|filter| filter.children().find(|node| node.is_element()));
            for calendar in &calendars {
                for item in self.shelf.items(calendar).await? {
                    if filter.is_none_or(|filter| self.passes(filter, &["VCALENDAR", "VEVENT"], &item)) {
                        self.add_item(&mut answers, calendar, &item, &wanted)?;
                    }
                }
            }
            return Ok(answers.into_response());
        }
        Ok(refusal(StatusCode::FORBIDDEN, Element::new(DAV, "supported-report")))
    }

    /// `parts` are the kinds of components an event is wrapped in, from the one the filter is about on.
    fn passes(&self, filter: Node, parts: &[&str], item: &Item) -> bool {
        let asks = |name| filter.children().any(|node| node.has_tag_name((CALDAV, name)));
        let is_there = parts.first().is_some_and(|part| filter.attribute("name") == Some(part));
        if asks("is-not-defined") {
            return !is_there;
        }
        is_there
            && filter.children().filter(Node::is_element).all(|node| match node.tag_name().name() {
                "comp-filter" => self.passes(node, &parts[1..], item),
                "time-range" => {
                    let moment = |name| node.attribute(name).and_then(read_moment);
                    self.shelf.happens(item, moment("start"), moment("end"))
                }
                "prop-filter" => says(node, item),
                _ => true,
            })
    }

    async fn put(&self, place: Place, headers: &HeaderMap, body: &str) -> Result<Response> {
        let Place::Item(calendar, name) = place else { return Ok(StatusCode::METHOD_NOT_ALLOWED.into_response()) };
        if body.len() > LARGEST_EVENT {
            return Ok(refusal(StatusCode::FORBIDDEN, Element::new(CALDAV, "max-resource-size")));
        }
        let calendar = self.shelf.calendar(calendar).await?;
        let before = self.shelf.item(&calendar, &name).await?;
        if !may_overwrite(headers, before.as_ref().map(Item::tag).as_deref()) {
            return Ok(StatusCode::PRECONDITION_FAILED.into_response());
        }
        let is_new = before.is_none();
        match self.shelf.put(&calendar, &name, body, before).await {
            // Without a tag, because the hub writes the event its own way. The program reads it again.
            Ok(()) if is_new => Ok(StatusCode::CREATED.into_response()),
            Ok(()) => Ok(StatusCode::NO_CONTENT.into_response()),
            Err(CalendarError::Conflict) => Ok(StatusCode::PRECONDITION_FAILED.into_response()),
            Err(CalendarError::Invalid(reason)) => {
                tracing::info!("A calendar program sent an event that cannot be saved: {reason}");
                Ok(refusal(StatusCode::FORBIDDEN, Element::new(CALDAV, "valid-calendar-data")))
            }
            Err(error) => Err(error.into()),
        }
    }

    async fn delete(&self, place: Place, headers: &HeaderMap) -> Result<Response> {
        // A whole calendar is only deleted in our own apps, where it is clear that it is gone for everybody.
        let Place::Item(calendar, name) = place else {
            return Ok(refusal(StatusCode::FORBIDDEN, Element::new(DAV, "need-privileges")));
        };
        let calendar = self.shelf.calendar(calendar).await?;
        let item = self.shelf.item(&calendar, &name).await?.ok_or_else(ApiError::not_found)?;
        if !may_overwrite(headers, Some(&item.tag())) {
            return Ok(StatusCode::PRECONDITION_FAILED.into_response());
        }
        self.shelf.delete(&calendar, item).await?;
        Ok(StatusCode::NO_CONTENT.into_response())
    }

    async fn restyle(&self, place: Place, body: &str) -> Result<Response> {
        let request = read_xml(body)?;
        let properties: Vec<Node> = request
            .descendants()
            .filter(|node| node.has_tag_name((DAV, "prop")))
            .flat_map(|prop| prop.children().filter(Node::is_element))
            .collect();
        let named = |node: &Node| Element::from(*node);
        let mut answers = Answers::default();
        let Place::Calendar(calendar) = place else {
            let all = properties.iter().map(named).collect();
            answers.add_parts(HOME, vec![(StatusCode::FORBIDDEN, all)]);
            return Ok(answers.into_response());
        };
        let calendar = self.shelf.calendar(calendar).await?;
        let href = address(&calendar);
        let value = |namespace, name| {
            let node = properties.iter().find(|node| node.has_tag_name((namespace, name)));
            node.and_then(|node| node.text()).map(str::trim).filter(|text| !text.is_empty())
        };
        let name = value(DAV, "displayname").map(str::to_owned);
        // Apple adds how solid it is.
        let color = value(APPLE, "calendar-color").map(|color| color.chars().take(7).collect());
        // Either all of it works or nothing. Programs also try to save things like the order of calendars, and the
        // hub politely keeps quiet about not caring.
        let done = if name.is_some() || color.is_some() {
            self.shelf.restyle(calendar, name, color).await.is_ok()
        } else {
            true
        };
        let code = if done { StatusCode::OK } else { StatusCode::FORBIDDEN };
        answers.add_parts(&href, vec![(code, properties.iter().map(named).collect())]);
        Ok(answers.into_response())
    }

    fn about_me(&self) -> Vec<Element> {
        let mut about = who();
        about.push(Element::new(DAV, "resourcetype").with(Element::new(DAV, "principal")));
        about.push(Element::new(DAV, "displayname").text("Private Home Hub"));
        about
    }

    fn about_home(&self) -> Vec<Element> {
        let mut about = who();
        about.push(Element::new(DAV, "resourcetype").with(Element::new(DAV, "collection")));
        about.push(Element::new(DAV, "displayname").text("Private Home Hub"));
        about.push(privileges(false));
        about
    }

    async fn about_calendar(&self, calendar: &Calendar, wanted: &Wanted) -> Result<Vec<Element>> {
        let details = &calendar.details;
        let new = Element::new;
        let mut about = who();
        about.extend([
            new(DAV, "resourcetype").with(new(DAV, "collection")).with(new(CALDAV, "calendar")),
            new(DAV, "displayname").text(&details.name),
            new(DAV, "getcontenttype").text("text/calendar; component=vevent"),
            new(DAV, "owner").with(Element::href(ME)),
            new(DAV, "supported-report-set").with_all(
                ["calendar-query", "calendar-multiget"]
                    .map(|report| new(DAV, "supported-report").with(new(DAV, "report").with(new(CALDAV, report)))),
            ),
            new(APPLE, "calendar-color").text(&details.color),
            new(CALDAV, "calendar-description").text(&details.description),
            new(CALDAV, "supported-calendar-component-set").with(new(CALDAV, "comp").attribute("name", "VEVENT")),
            new(CALDAV, "supported-calendar-data").with(
                new(CALDAV, "calendar-data").attribute("content-type", "text/calendar").attribute("version", "2.0"),
            ),
            new(CALDAV, "max-resource-size").text(LARGEST_EVENT.to_string()),
            privileges(self.can_write && details.content.can_change()),
        ]);
        if wanted.names(CALENDAR_SERVER, "getctag") || wanted.names(DAV, "getetag") {
            let items = self.shelf.items(calendar).await?;
            let state = tag(items.iter().map(Item::tag).chain([details.name.clone(), details.color.clone()]));
            about.push(new(CALENDAR_SERVER, "getctag").text(state.trim_matches('"')));
            about.push(new(DAV, "getetag").text(state));
        }
        Ok(about)
    }

    fn add_item(&self, answers: &mut Answers, calendar: &Calendar, item: &Item, wanted: &Wanted) -> Result<()> {
        let new = Element::new;
        let mut about = vec![
            new(DAV, "resourcetype"),
            new(DAV, "getetag").text(item.tag()),
            new(DAV, "getcontenttype").text("text/calendar; charset=utf-8; component=vevent"),
            new(DAV, "current-user-principal").with(Element::href(ME)),
            privileges(self.can_write && calendar.details.content.can_change()),
        ];
        if wanted.names(CALDAV, "calendar-data") {
            about.push(new(CALDAV, "calendar-data").text(self.shelf.file(item)?));
        }
        answers.add(&format!("{}{}", address(calendar), encode(&item.name)), wanted, about);
        Ok(())
    }
}

fn address(calendar: &Calendar) -> String {
    format!("{HOME}{}/", calendar.id)
}

/// Leads programs from any address to the person and all calendars.
fn who() -> Vec<Element> {
    vec![
        Element::new(DAV, "current-user-principal").with(Element::href(ME)),
        Element::new(DAV, "principal-URL").with(Element::href(ME)),
        Element::new(CALDAV, "calendar-home-set").with(Element::href(HOME)),
    ]
}

fn privileges(can_write: bool) -> Element {
    let write: &[_] = if can_write { &["write", "write-content", "write-properties", "bind", "unbind"] } else { &[] };
    let all = ["read", "read-current-user-privilege-set"].iter().chain(write);
    let all = all.map(|name| Element::new(DAV, "privilege").with(Element::new(DAV, name)));
    Element::new(DAV, "current-user-privilege-set").with_all(all)
}

fn read_xml(text: &str) -> Result<Document<'_>> {
    Document::parse(text).map_err(|error| ApiError::bad_request(format!("This can't be read: {error}")))
}

/// Such as `20270105T000000Z`.
fn read_moment(text: &str) -> Option<Timestamp> {
    let clock = DateTime::strptime("%Y%m%dT%H%M%SZ", text).ok()?;
    TimeZone::UTC.to_timestamp(clock).ok()
}

/// Whether an event has a property that a filter looks for.
fn says(filter: Node, item: &Item) -> bool {
    let text = filter.attribute("name").and_then(|name| item.says(name));
    filter.children().filter(Node::is_element).all(|node| match node.tag_name().name() {
        "is-not-defined" => text.is_none(),
        "text-match" => {
            let wanted = node.text().unwrap_or_default().to_lowercase();
            let found = text.as_ref().is_some_and(|text| text.to_lowercase().contains(&wanted));
            found != (node.attribute("negate-condition") == Some("yes"))
        }
        _ => text.is_some(),
    }) && (text.is_some() || filter.children().any(|node| node.is_element()))
}
