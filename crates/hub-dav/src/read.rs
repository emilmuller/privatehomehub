//! What another server says, for whoever is the program and not the server.

use axum::http::StatusCode;
use roxmltree::{Document, Node};

use crate::DAV;

/// What a server says about one of the things that were asked about.
pub struct Said<'a> {
    /// As the server wrote it: often only a path, see [`crate::place`].
    pub href: &'a str,
    /// About the thing as a whole, such as that it is gone.
    pub status: Option<StatusCode>,
    has: Vec<Node<'a, 'a>>,
}

impl<'a> Said<'a> {
    pub fn property(&self, namespace: &str, name: &str) -> Option<Node<'a, 'a>> {
        self.has.iter().find(|node| node.has_tag_name((namespace, name))).copied()
    }

    /// The words in a property. `None` if there are none.
    pub fn text(&self, namespace: &str, name: &str) -> Option<&'a str> {
        words(self.property(namespace, name)?)
    }

    /// The address in a property, such as where somebody keeps their calendars.
    pub fn address(&self, namespace: &str, name: &str) -> Option<&'a str> {
        words(find(self.property(namespace, name)?, "href")?)
    }

    pub fn is_a(&self, namespace: &str, kind: &str) -> bool {
        self.property(DAV, "resourcetype")
            .is_some_and(|types| types.children().any(|t| t.has_tag_name((namespace, kind))))
    }
}

/// Reads a `multistatus`. Properties the server does not have are left out.
pub fn read_answers<'a>(document: &'a Document<'a>) -> Vec<Said<'a>> {
    let responses = document.root_element().children().filter(|node| node.has_tag_name((DAV, "response")));
    let said = responses.filter_map(|response| {
        let children = || response.children();
        let works = |part: &Node| find(*part, "status").and_then(status).is_none_or(|code| code.is_success());
        let parts = children().filter(|node| node.has_tag_name((DAV, "propstat"))).filter(works);
        Some(Said {
            href: words(find(response, "href")?)?,
            status: find(response, "status").and_then(status),
            has: parts.filter_map(|part| find(part, "prop")).flat_map(|prop| prop.children()).collect(),
        })
    });
    said.collect()
}

/// What to say next time to hear only what is new since then (RFC 6578).
pub fn sync_token<'a>(document: &'a Document<'a>) -> Option<&'a str> {
    words(find(document.root_element(), "sync-token")?)
}

fn find<'a>(node: Node<'a, 'a>, name: &str) -> Option<Node<'a, 'a>> {
    node.children().find(|child| child.has_tag_name((DAV, name)))
}

fn words<'a>(node: Node<'a, 'a>) -> Option<&'a str> {
    node.text().map(str::trim).filter(|text| !text.is_empty())
}

/// Such as `HTTP/1.1 404 Not Found`.
fn status(node: Node) -> Option<StatusCode> {
    node.text()?.split_whitespace().nth(1)?.parse().ok()
}
