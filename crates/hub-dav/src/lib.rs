//! The WebDAV (RFC 4918) that calendars, contacts and files have in common.
//!
//! A feature describes each thing it has as a list of properties. This crate reads what a program asks for, picks the
//! right ones and writes the answer. It knows nothing about where things are stored.

mod read;
mod xml;

use std::borrow::Cow;

use axum::{
    http::{HeaderMap, HeaderValue, StatusCode, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};

pub use read::{Said, read_answers, sync_token};
pub use roxmltree;
pub use xml::{APPLE, CALDAV, CALENDAR_SERVER, DAV, Element, Name};

/// What stays readable in an address.
const IN_PATHS: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~').remove(b'@');

/// One part of a path, so that any name fits between two slashes.
pub fn encode(part: &str) -> Cow<'_, str> {
    utf8_percent_encode(part, IN_PATHS).into()
}

/// The path of an address, which programs send with or without the server in front.
pub fn path_of(href: &str) -> Option<String> {
    let path = match href.split_once("://") {
        Some((_, rest)) => &rest[rest.find('/')?..],
        None => href,
    };
    Some(percent_decode_str(path.trim()).decode_utf8().ok()?.into_owned())
}

/// Where something is: the address of a server's answer and what it wrote there. The same place is always written the
/// same way, although servers do not agree on which letters need to be escaped.
pub fn place(base: &str, href: &str) -> Option<String> {
    let mut url = url::Url::parse(base).ok()?.join(href).ok()?;
    let parts = url.path().split('/').map(|part| percent_decode_str(part).collect::<Vec<u8>>());
    let path: Vec<String> = parts.map(|part| percent_encoding::percent_encode(&part, IN_PATHS).to_string()).collect();
    url.set_path(&path.join("/"));
    Some(url.into())
}

/// Whether a program also wants to know about what is inside. Without the header it would want everything below, which
/// no server gives it, so one level has to do.
pub fn looks_inside(headers: &HeaderMap) -> bool {
    headers.get("depth").is_none_or(|depth| depth != "0")
}

/// The properties a program asks for.
pub enum Wanted {
    All,
    /// Only what they are called.
    Names,
    These(Vec<Name>),
}

impl Wanted {
    /// Reads them from a `propfind` or a report. An empty request asks for everything.
    pub fn read(request: Option<roxmltree::Node>) -> Self {
        let child = |name| request.and_then(|request| request.children().find(|node| node.has_tag_name((DAV, name))));
        if child("propname").is_some() {
            return Self::Names;
        }
        match child("prop") {
            Some(prop) => Self::These(prop.children().filter(|node| node.is_element()).map(xml::name_of).collect()),
            None => Self::All,
        }
    }

    /// Whether a property that takes some effort is worth it.
    pub fn names(&self, namespace: &str, name: &str) -> bool {
        matches!(self, Self::These(names) if names.iter().any(|(ns, local)| ns == namespace && local == name))
    }
}

/// An answer about several things at once.
#[derive(Default)]
pub struct Answers(Vec<Element>);

impl Answers {
    /// `has` is everything there is to say about the thing at an address. Text too long to belong into every answer
    /// should only be in there if it is wanted.
    pub fn add(&mut self, href: &str, wanted: &Wanted, has: Vec<Element>) {
        let (found, missing) = match wanted {
            Wanted::All => (has, vec![]),
            Wanted::Names => (has.into_iter().map(|property| Element::named(property.name)).collect(), vec![]),
            Wanted::These(names) => {
                let mut has = has;
                let (mut found, mut missing) = (vec![], vec![]);
                for name in names {
                    match has.iter().position(|property| property.name == *name) {
                        Some(index) => found.push(has.swap_remove(index)),
                        None => missing.push(Element::named(name.clone())),
                    }
                }
                (found, missing)
            }
        };
        self.add_parts(href, vec![(StatusCode::OK, found), (StatusCode::NOT_FOUND, missing)]);
    }

    /// For changes of properties, where some can work and others not.
    pub fn add_parts(&mut self, href: &str, parts: Vec<(StatusCode, Vec<Element>)>) {
        let mut response = response(href);
        let empty = parts.iter().all(|(_, properties)| properties.is_empty());
        for (index, (code, properties)) in parts.into_iter().enumerate() {
            if !properties.is_empty() || (empty && index == 0) {
                let prop = Element::new(DAV, "prop").with_all(properties);
                response = response.with(Element::new(DAV, "propstat").with(prop).with(status(code)));
            }
        }
        self.0.push(response);
    }

    /// For something that is not there.
    pub fn add_status(&mut self, href: &str, code: StatusCode) {
        self.0.push(response(href).with(status(code)));
    }
}

fn response(href: &str) -> Element {
    Element::new(DAV, "response").with(Element::href(href))
}

fn status(code: StatusCode) -> Element {
    Element::new(DAV, "status").text(format!("HTTP/1.1 {code}"))
}

impl IntoResponse for Answers {
    fn into_response(self) -> Response {
        xml_response(StatusCode::MULTI_STATUS, &Element::new(DAV, "multistatus").with_all(self.0))
    }
}

/// A refusal in a way that programs understand, such as `valid-calendar-data`.
pub fn refusal(code: StatusCode, reason: Element) -> Response {
    xml_response(code, &Element::new(DAV, "error").with(reason))
}

fn xml_response(code: StatusCode, element: &Element) -> Response {
    let mut response = (code, element.document()).into_response();
    response.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static("application/xml; charset=utf-8"));
    response
}

/// Checks `If-Match` and `If-None-Match`, which keep programs from overwriting what somebody else just did. `now` is
/// the tag of what is there, if anything is.
pub fn may_overwrite(headers: &HeaderMap, now: Option<&str>) -> bool {
    let lists = |name: &str| {
        let mut values = headers.get_all(name).iter().filter_map(|value| value.to_str().ok()).peekable();
        values.peek()?;
        // A weak tag comes from something in between that changed the way it was sent, not what was sent.
        let tags = values.flat_map(|value| value.split(',')).map(|tag| tag.trim().trim_start_matches("W/"));
        Some(tags.map(str::to_owned).collect::<Vec<_>>())
    };
    let is_listed = |tags: Vec<String>| now.is_some_and(|now| tags.iter().any(|tag| tag == "*" || tag == now));
    lists("if-match").is_none_or(is_listed) && !lists("if-none-match").is_some_and(is_listed)
}

/// A tag for the current state of something. The same parts always give the same tag, whichever version of the hub
/// made it. Not for secrets.
pub fn tag(parts: impl IntoIterator<Item = impl AsRef<[u8]>>) -> String {
    format!("\"{:032x}\"", digest(parts))
}

/// The number behind a [`tag`], for names that have to stay the same.
pub fn digest(parts: impl IntoIterator<Item = impl AsRef<[u8]>>) -> u128 {
    // FNV-1a
    let mut hash: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    for part in parts {
        for byte in part.as_ref().iter().chain(&[0xff]) {
            hash = (hash ^ u128::from(*byte)).wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b);
        }
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_what_is_there_and_what_is_not() {
        let request = r#"<propfind xmlns="DAV:" xmlns:x="urn:odd"><prop><displayname/><x:mood/></prop></propfind>"#;
        let request = roxmltree::Document::parse(request).unwrap();
        let wanted = Wanted::read(Some(request.root_element()));
        assert!(wanted.names(DAV, "displayname") && !wanted.names(DAV, "getetag"));
        let mut answers = Answers::default();
        let has = vec![Element::new(DAV, "getetag"), Element::new(DAV, "displayname").text("Mum & Dad <3")];
        answers.add("/a%20b/", &wanted, has);
        answers.add_status("/gone", StatusCode::NOT_FOUND);
        let text = Element::new(DAV, "multistatus").with_all(answers.0).document();

        let read = roxmltree::Document::parse(&text).unwrap();
        let name = read.descendants().find(|node| node.has_tag_name((DAV, "displayname"))).unwrap();
        assert_eq!(name.text(), Some("Mum & Dad <3"));
        assert!(read.descendants().any(|node| node.has_tag_name(("urn:odd", "mood"))));
        assert!(!text.contains("getetag") && text.contains("HTTP/1.1 404 Not Found"), "{text}");
    }

    #[test]
    fn nobody_overwrites_what_they_have_not_seen() {
        let allows = |name: &'static str, value: &'static str, now: Option<&str>| {
            let headers = HeaderMap::from_iter([(name.parse().unwrap(), HeaderValue::from_static(value))]);
            may_overwrite(&headers, now)
        };
        let now = Some("\"b\"");
        assert!(allows("if-match", "\"a\", W/\"b\"", now) && !allows("if-match", "\"a\"", now));
        assert!(allows("if-match", "*", now) && !allows("if-match", "*", None));
        assert!(!allows("if-none-match", "*", now) && allows("if-none-match", "*", None));
        assert!(may_overwrite(&HeaderMap::new(), now));
    }

    #[test]
    fn reads_what_other_servers_say() {
        let text = r#"<multistatus xmlns="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
            <response><href>/cal/a%40b/</href>
                <propstat><prop><resourcetype><collection/><c:calendar/></resourcetype><displayname>Team</displayname></prop>
                    <status>HTTP/1.1 200 OK</status></propstat>
                <propstat><prop><getetag/></prop><status>HTTP/1.1 404 Not Found</status></propstat></response>
            <response><href>/cal/old.ics</href><status>HTTP/1.1 404 Not Found</status></response>
            <sync-token>urn:7</sync-token></multistatus>"#;
        let document = roxmltree::Document::parse(text).unwrap();
        let [team, old] = &read_answers(&document)[..] else { panic!() };
        assert!(team.is_a(CALDAV, "calendar") && !team.is_a(CALDAV, "schedule-inbox"));
        assert_eq!((team.text(DAV, "displayname"), team.property(DAV, "getetag").is_none()), (Some("Team"), true));
        assert_eq!((old.status, sync_token(&document)), (Some(StatusCode::NOT_FOUND), Some("urn:7")));
        let base = "https://cal.example/dav/";
        assert_eq!(place(base, team.href).unwrap(), place(base, "https://cal.example:443/cal/a@b/").unwrap());
    }

    #[test]
    fn paths_survive_the_way() {
        let name = "Søndag 1/2?.ics";
        assert_eq!(path_of(&format!("https://hub.example/x/{}", encode(name))).unwrap(), format!("/x/{name}"));
        assert_eq!(path_of("/x/%40me").unwrap(), "/x/@me");
        assert_ne!(tag(["ab", "c"]), tag(["a", "bc"]));
    }
}
