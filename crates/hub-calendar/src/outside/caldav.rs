//! The hub as a calendar program: reads and changes calendars at any service that speaks CalDAV (RFC 4791), and those
//! that other homes share with this one.

use std::collections::HashMap;

use axum::body::to_bytes;
use hub_dav::{
    APPLE, CALDAV, CALENDAR_SERVER, DAV, Element, encode, place, read_answers,
    roxmltree::{Document, Node},
    sync_token,
};
use hub_homes::{Homes, HomesError};
use hub_internet::{
    Internet, Method, Problem, Request,
    reqwest::{
        StatusCode,
        header::{CONTENT_TYPE, ETAG, HeaderMap, HeaderName, HeaderValue, IF_MATCH, IF_NONE_MATCH, RETRY_AFTER},
    },
};
use hub_protocol::homes::CALENDARS;
use uuid::Uuid;

/// How many events to get at once. Some services refuse more.
const AT_ONCE: usize = 50;

const LARGEST: usize = 64 * 1024 * 1024;

/// Why something did not work, in words for people.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Trouble {
    /// The service does not know this name with this password (any more).
    #[error("{0}")]
    SignIn(String),
    /// It may work later.
    #[error("{0}")]
    Later(String),
    /// It understood and does not want to.
    #[error("{0}")]
    Refused(String),
    /// There is nothing there.
    #[error("There is nothing at this address")]
    Gone,
}

type Result<T> = std::result::Result<T, Trouble>;

impl From<Problem> for Trouble {
    fn from(problem: Problem) -> Self {
        match problem {
            Problem::Unreachable(_) => Self::Later("The calendar server can't be reached right now".into()),
            other => Self::Refused(other.to_string()),
        }
    }
}

impl From<hub_accounts::Error> for Trouble {
    fn from(error: hub_accounts::Error) -> Self {
        match error {
            hub_accounts::Error::SignIn(words) => Self::SignIn(words),
            hub_accounts::Error::Later(words) => Self::Later(words),
            other => Self::Later(other.to_string()),
        }
    }
}

/// A calendar as a service describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub address: String,
    pub name: String,
    pub color: Option<String>,
    pub can_write: bool,
}

/// An event at the service, with its changed occurrences.
#[derive(Debug, Clone)]
pub struct Entry {
    pub address: String,
    pub tag: Option<String>,
    pub text: String,
}

/// What is different since the last look.
#[derive(Debug, Default)]
pub struct News {
    /// To say next time. `None` if the service has nothing like that, so everything is compared every time.
    pub token: Option<String>,
    pub found: Vec<Entry>,
    pub gone: Vec<String>,
}

pub enum Written {
    /// With its new tag, if the service left it exactly as it was sent.
    Done(Option<String>),
    /// Somebody else changed it first.
    TooLate,
}

impl From<HomesError> for Trouble {
    fn from(error: HomesError) -> Self {
        match error {
            HomesError::NotFound => Self::Gone,
            _ => Self::Later("The other home isn't online right now".into()),
        }
    }
}

/// Speaks with one account, or with the hub of another home.
pub enum Client<'a> {
    Internet { internet: &'a Internet, key: HeaderValue },
    Home { homes: &'a Homes, home: Uuid, item: &'a str },
}

struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    /// Empty if it did not work.
    body: Vec<u8>,
}

/// Where the calendars of another home are. Only a [`Client`] of that home knows what to do with it.
pub fn address_there(home: Uuid, calendar: &str) -> String {
    format!("home://{home}/calendars/{}/", encode(calendar))
}

fn prop(names: &[(&'static str, &'static str)]) -> Element {
    Element::new(DAV, "prop").with_all(names.iter().map(|(namespace, name)| Element::new(namespace, name)))
}

fn propfind(names: &[(&'static str, &'static str)]) -> Element {
    Element::new(DAV, "propfind").with(prop(names))
}

fn method(name: &'static str) -> Method {
    Method::from_bytes(name.as_bytes()).expect("a method")
}

fn parse(text: &str) -> Result<Document<'_>> {
    Document::parse(text).map_err(|_| Trouble::Refused("There are no calendars at this address".into()))
}

impl Client<'_> {
    async fn send(&self, method: Method, address: &str, headers: HeaderMap, body: String) -> Result<Answer> {
        let response = match self {
            Self::Internet { internet, key } => {
                let request = Request { method, address, headers, body: body.into(), key: Some(key) };
                let answer = internet.send(request).await?;
                let (status, headers) = (answer.status(), answer.headers().clone());
                let body = if status.is_success() { hub_internet::read(answer, LARGEST).await? } else { vec![] };
                Answer { status, headers, body }
            }
            Self::Home { homes, home, item } => {
                let is_change = matches!(method, Method::PUT | Method::DELETE);
                let mut request = axum::extract::Request::new(body.into());
                *request.method_mut() = method;
                *request.uri_mut() = path(address).and_then(|path| path.parse().ok()).ok_or(Trouble::Gone)?;
                *request.headers_mut() = headers;
                let (parts, body) = homes.ask(*home, request).await?.into_parts();
                let body =
                    if parts.status.is_success() { to_bytes(body, LARGEST).await } else { Ok(Default::default()) };
                let body = body.map_err(|_| Trouble::Later("The connection to the other home was lost".into()))?;
                if is_change && parts.status.is_success() {
                    homes.changed_theirs(*home, CALENDARS, item, None);
                }
                Answer { status: parts.status, headers: parts.headers, body: body.into() }
            }
        };
        let status = response.status;
        let refused = |what: &str| Err(Trouble::Refused(what.into()));
        match status {
            StatusCode::UNAUTHORIZED => Err(self.wrong()),
            StatusCode::NOT_FOUND | StatusCode::GONE => Err(Trouble::Gone),
            // Passed on, because it means something else for every question.
            StatusCode::FORBIDDEN | StatusCode::CONFLICT | StatusCode::PRECONDITION_FAILED => Ok(response),
            StatusCode::TOO_MANY_REQUESTS | StatusCode::REQUEST_TIMEOUT => {
                let wait = response.headers.get(RETRY_AFTER).and_then(|wait| wait.to_str().ok()).unwrap_or("a while");
                tracing::debug!("A calendar service wants the hub to wait: {wait}");
                Err(Trouble::Later("The hub sent too many requests".into()))
            }
            StatusCode::PAYLOAD_TOO_LARGE | StatusCode::INSUFFICIENT_STORAGE => refused("There isn't enough space"),
            status if status.is_server_error() => {
                Err(Trouble::Later(format!("The calendar server has a problem right now ({status})")))
            }
            status if status.is_client_error() => {
                Err(Trouble::Refused(format!("The calendar server rejected the change ({status})")))
            }
            _ => Ok(response),
        }
    }

    /// Why a service does not let the hub in.
    fn wrong(&self) -> Trouble {
        match self {
            Self::Internet { key, .. } if key.as_bytes().starts_with(b"Bearer ") => hub_accounts::again().into(),
            _ => Trouble::SignIn("The username or password is incorrect".into()),
        }
    }

    async fn ask(&self, name: &'static str, address: &str, depth: &'static str, body: &Element) -> Result<String> {
        let mut headers = HeaderMap::new();
        headers.insert(HeaderName::from_static("depth"), HeaderValue::from_static(depth));
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/xml; charset=utf-8"));
        let response = self.send(method(name), address, headers, body.document()).await?;
        match response.status {
            StatusCode::MULTI_STATUS => {}
            StatusCode::FORBIDDEN | StatusCode::CONFLICT => {
                return Err(Trouble::Refused("The calendar server denied access to the hub".into()));
            }
            _ => return Err(Trouble::Refused("There are no calendars at this address".into())),
        }
        String::from_utf8(response.body).map_err(|_| Trouble::Refused("There are no calendars at this address".into()))
    }

    /// Finds all calendars of an account, beginning at any address of the service.
    pub async fn calendars(&self, places: &[String]) -> Result<Vec<Found>> {
        let mut trouble = Trouble::Refused("There are no calendars at this address".into());
        for place in places {
            match self.calendars_from(place).await {
                Ok(found) => return Ok(found),
                // Of all that can go wrong, a wrong password says most.
                Err(why) if !matches!(trouble, Trouble::SignIn(_)) => trouble = why,
                Err(_) => {}
            }
        }
        Err(trouble)
    }

    async fn calendars_from(&self, start: &str) -> Result<Vec<Found>> {
        const ABOUT: &[(&str, &str)] = &[
            (DAV, "resourcetype"),
            (DAV, "displayname"),
            (DAV, "current-user-principal"),
            (DAV, "current-user-privilege-set"),
            (CALDAV, "calendar-home-set"),
            (CALDAV, "supported-calendar-component-set"),
            (APPLE, "calendar-color"),
        ];
        let mut home = None;
        let mut next = start.to_owned();
        // From where we are to who is asking, and from there to their calendars.
        for _ in 0..3 {
            let text = self.ask("PROPFIND", &next, "0", &propfind(ABOUT)).await?;
            let document = parse(&text)?;
            let said = read_answers(&document);
            let Some(said) = said.first() else { break };
            if said.is_a(CALDAV, "calendar") {
                return Ok(calendar(&next, said).into_iter().collect());
            }
            if let Some(found) = said.address(CALDAV, "calendar-home-set") {
                home = place(&next, found);
                break;
            }
            let Some(principal) = said.address(DAV, "current-user-principal").and_then(|found| place(&next, found))
            else {
                break;
            };
            if principal == next {
                break;
            }
            next = principal;
        }
        // Some only have a folder with calendars in it.
        let home = home.unwrap_or(next);
        let text = self.ask("PROPFIND", &home, "1", &propfind(ABOUT)).await?;
        let document = parse(&text)?;
        let found: Vec<Found> = read_answers(&document).iter().filter_map(|said| calendar(&home, said)).collect();
        if found.is_empty() {
            return Err(Trouble::Refused("There are no calendars in this account".into()));
        }
        Ok(found)
    }

    /// What is new in a calendar. `known` are the events that were seen before, with their tags.
    pub async fn news(
        &self,
        calendar: &str,
        token: Option<&str>,
        known: &HashMap<String, Option<String>>,
    ) -> Result<News> {
        let asked = propfind(&[(DAV, "sync-token"), (CALENDAR_SERVER, "getctag")]);
        let text = self.ask("PROPFIND", calendar, "0", &asked).await?;
        let now = {
            let document = parse(&text)?;
            let said = read_answers(&document);
            let said = said.first().ok_or(Trouble::Gone)?;
            // The first letter says which of the two it is.
            let sync = said.text(DAV, "sync-token").map(|token| format!("s{token}"));
            sync.or_else(|| said.text(CALENDAR_SERVER, "getctag").map(|tag| format!("c{tag}")))
        };
        if now.is_some() && now.as_deref() == token {
            return Ok(News { token: now, ..News::default() });
        }
        let since = token.and_then(|token| token.strip_prefix('s'));
        let changes = match since {
            Some(since) => self.changes(calendar, since).await?,
            None => None,
        };
        let (token, listed, mut gone) = match changes {
            Some((token, listed, gone)) => (Some(format!("s{token}")), listed, gone),
            None => {
                let listed = self.list(calendar).await?;
                let is_listed = |address: &String| listed.iter().any(|(listed, _)| listed == address);
                let gone = known.keys().filter(|address| !is_listed(address)).cloned().collect();
                (now, listed, gone)
            }
        };
        let is_new = |(address, tag): &(String, Option<String>)| {
            known.get(address).is_none_or(|known| known.is_none() || known != tag)
        };
        let wanted: Vec<String> = listed.into_iter().filter(is_new).map(|(address, _)| address).collect();
        let found = self.fetch(calendar, &wanted).await?;
        // Between the two questions somebody can have deleted one.
        gone.extend(
            wanted
                .into_iter()
                .filter(|address| known.contains_key(address) && !found.iter().any(|entry| entry.address == *address)),
        );
        gone.retain(|address| known.contains_key(address));
        Ok(News { token, found, gone })
    }

    /// Everything in a calendar with its tags.
    async fn list(&self, calendar: &str) -> Result<Vec<(String, Option<String>)>> {
        let asked = propfind(&[(DAV, "getetag"), (DAV, "resourcetype")]);
        let text = self.ask("PROPFIND", calendar, "1", &asked).await?;
        let document = parse(&text)?;
        let own = place(calendar, "");
        let listed =
            read_answers(&document).into_iter().filter(|said| !said.is_a(DAV, "collection")).filter_map(|said| {
                let address = place(calendar, said.href)?;
                (Some(&address) != own.as_ref()).then(|| (address, said.text(DAV, "getetag").map(str::to_owned)))
            });
        Ok(listed.collect())
    }

    /// Asks only for what is different (RFC 6578). `None` if the service has forgotten the last time.
    #[allow(clippy::type_complexity)]
    async fn changes(
        &self,
        calendar: &str,
        since: &str,
    ) -> Result<Option<(String, Vec<(String, Option<String>)>, Vec<String>)>> {
        let mut since = since.to_owned();
        let mut listed: HashMap<String, Option<String>> = HashMap::new();
        let mut gone: Vec<String> = vec![];
        for _ in 0..1000 {
            let asked = Element::new(DAV, "sync-collection")
                .with(Element::new(DAV, "sync-token").text(since.as_str()))
                .with(Element::new(DAV, "sync-level").text("1"))
                .with(prop(&[(DAV, "getetag")]));
            let text = match self.ask("REPORT", calendar, "0", &asked).await {
                Ok(text) => text,
                Err(Trouble::Refused(_)) => return Ok(None),
                Err(trouble) => return Err(trouble),
            };
            let document = parse(&text)?;
            let Some(token) = sync_token(&document) else { return Ok(None) };
            let mut is_all = true;
            for said in read_answers(&document) {
                let Some(address) = place(calendar, said.href) else { continue };
                match said.status {
                    Some(StatusCode::NOT_FOUND) => {
                        listed.remove(&address);
                        gone.push(address);
                    }
                    Some(StatusCode::INSUFFICIENT_STORAGE) => is_all = false,
                    _ => {
                        if let Some(tag) = said.text(DAV, "getetag") {
                            gone.retain(|gone| *gone != address);
                            listed.insert(address, Some(tag.into()));
                        }
                    }
                }
            }
            if is_all || token == since {
                return Ok(Some((token.into(), listed.into_iter().collect(), gone)));
            }
            since = token.into();
        }
        Ok(None)
    }

    /// Gets events by their addresses. The ones that are not there any more are left out.
    pub async fn fetch(&self, calendar: &str, addresses: &[String]) -> Result<Vec<Entry>> {
        let mut entries = vec![];
        for some in addresses.chunks(AT_ONCE) {
            let paths = some.iter().filter_map(|address| Some(Element::href(path(address)?)));
            let asked = Element::new(CALDAV, "calendar-multiget")
                .with(prop(&[(DAV, "getetag"), (CALDAV, "calendar-data")]))
                .with_all(paths);
            let text = self.ask("REPORT", calendar, "1", &asked).await?;
            let document = parse(&text)?;
            entries.extend(read_answers(&document).into_iter().filter_map(|said| {
                Some(Entry {
                    address: place(calendar, said.href)?,
                    tag: said.text(DAV, "getetag").map(str::to_owned),
                    text: said.text(CALDAV, "calendar-data")?.to_owned(),
                })
            }));
        }
        Ok(entries)
    }

    /// Saves an event. `tag` is what it has to be there now. Without one, nothing may be there yet.
    pub async fn put(&self, address: &str, tag: Option<&str>, text: &str) -> Result<Written> {
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("text/calendar; charset=utf-8"));
        only_if(&mut headers, tag);
        let response = self.send(Method::PUT, address, headers, text.to_owned()).await?;
        match response.status {
            StatusCode::PRECONDITION_FAILED => Ok(Written::TooLate),
            StatusCode::FORBIDDEN | StatusCode::CONFLICT => {
                Err(Trouble::Refused("The hub has no permission to change this event".into()))
            }
            _ => {
                let tag = response.headers.get(ETAG).and_then(|tag| tag.to_str().ok());
                // A weak one means that it may not be quite the same.
                Ok(Written::Done(tag.filter(|tag| !tag.starts_with("W/")).map(str::to_owned)))
            }
        }
    }

    pub async fn delete(&self, address: &str, tag: Option<&str>) -> Result<Written> {
        let mut headers = HeaderMap::new();
        if tag.is_some() {
            only_if(&mut headers, tag);
        }
        match self.send(Method::DELETE, address, headers, String::new()).await {
            // Somebody else had the same idea.
            Err(Trouble::Gone) => Ok(Written::Done(None)),
            Err(trouble) => Err(trouble),
            Ok(response) => match response.status {
                StatusCode::PRECONDITION_FAILED => Ok(Written::TooLate),
                StatusCode::FORBIDDEN | StatusCode::CONFLICT => {
                    Err(Trouble::Refused("The hub has no permission to delete this event".into()))
                }
                _ => Ok(Written::Done(None)),
            },
        }
    }
}

fn only_if(headers: &mut HeaderMap, tag: Option<&str>) {
    match tag.map(HeaderValue::from_str) {
        Some(Ok(tag)) => headers.insert(IF_MATCH, tag),
        _ => headers.insert(IF_NONE_MATCH, HeaderValue::from_static("*")),
    };
}

/// An address without the server in front, as some services insist on.
fn path(address: &str) -> Option<&str> {
    let (_, rest) = address.split_once("://")?;
    Some(&rest[rest.find('/')?..])
}

/// Where a new event goes.
pub fn new_address(calendar: &str, name: &str) -> String {
    format!("{}/{}.ics", calendar.trim_end_matches('/'), encode(name))
}

fn calendar(base: &str, said: &hub_dav::Said) -> Option<Found> {
    let has = |node: Node, namespace: &str, name: &str| node.descendants().any(|n| n.has_tag_name((namespace, name)));
    let takes_events = said.property(CALDAV, "supported-calendar-component-set").is_none_or(|kinds| {
        kinds.children().filter_map(|kind| kind.attribute("name")).any(|kind| kind.eq_ignore_ascii_case("VEVENT"))
    });
    if !said.is_a(CALDAV, "calendar") || !takes_events {
        return None;
    }
    let can_write = said
        .property(DAV, "current-user-privilege-set")
        .is_none_or(|may| ["all", "write", "write-content", "bind"].iter().any(|name| has(may, DAV, name)));
    let color = said.text(APPLE, "calendar-color").map(|color| color.chars().take(7).collect::<String>());
    let is_color = |color: &String| crate::check_color(color).is_ok();
    Some(Found {
        address: place(base, said.href)?,
        name: said.text(DAV, "displayname").unwrap_or("Calendar").chars().take(60).collect(),
        color: color.filter(is_color).map(|color| color.to_uppercase()),
        can_write,
    })
}
