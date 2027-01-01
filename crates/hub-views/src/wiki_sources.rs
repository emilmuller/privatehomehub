//! Where something on a page of the wiki is known from: what it is called, and what number it has.

use hub_protocol::{
    tables::RowOrigin,
    wiki::{NewWikiSource, SaidIn, WikiSource},
};
use hub_words::shortened;
use jiff::tz::TimeZone;
use uuid::Uuid;

use crate::{activity::name_of, kinds::kind_in_words};

/// Longer words are cut, because this is for a glance.
const LONGEST: usize = 280;

/// What it says in short: its name, or the words themselves.
pub fn title(source: &WikiSource) -> String {
    match (source.kind.as_str(), &source.by) {
        ("hand", Some(by)) => format!("Added by {by}"),
        ("hand", None) => "Added by hand".into(),
        ("shared", Some(by)) => format!("Shared by {by}"),
        ("memo", _) if !source.text.is_empty() => format!("“{}”", short(&source.text)),
        _ if source.title.is_empty() => kind_in_words(&source.kind),
        _ => short(&source.title),
    }
}

/// What it is, who said so, and when.
pub fn details(source: &WikiSource, zone: &TimeZone) -> String {
    let mut words = Vec::new();
    match source.kind.as_str() {
        "hand" | "shared" => {}
        "memo" => {
            words.extend(source.by.clone());
            if source.talk.is_some() {
                let place = match source.said_in {
                    SaidIn::Assistant => "Assistant",
                    SaidIn::Chat => "Chat",
                    SaidIn::Post => "Posts",
                };
                words.push(place.into());
            }
        }
        "web" => words.push(host(source.address.as_deref().unwrap_or_default()).to_owned()),
        kind => {
            words.push(kind_in_words(kind));
            words.extend(source.by.clone());
        }
    }
    if let Some(at) = source.at {
        words.push(at.to_zoned_datetime(zone.clone()).strftime("%-d %B %Y").to_string());
    }
    if source.outside {
        words.push("From outside your home".into());
    }
    words.join(" · ")
}

/// Where the values of a row are from: what says so, or who entered them, and below that when, and for which columns.
pub fn origin(origin: &RowOrigin, me: Option<Uuid>, zone: &TimeZone) -> (String, String) {
    let on = origin.at.to_zoned_datetime(zone.clone()).strftime("%-d %B %Y").to_string();
    let (first, second) = match &origin.source {
        Some(source) => (title(source), details(source, zone)),
        None if origin.by_assistant => ("Added by the assistant".into(), on),
        None => {
            let by = name_of(origin.by.as_ref(), me);
            (format!("Added by {}", if by == "You" { "you" } else { by }), on)
        }
    };
    let columns = origin.columns.join(", ");
    (first, [second, columns].into_iter().filter(|words| !words.is_empty()).collect::<Vec<_>>().join(" · "))
}

/// The number that each source of a page has for whoever reads it. Somebody who wrote on the page twice in one day is one
/// source to them.
pub fn numbers(sources: &[WikiSource], zone: &TimeZone) -> Vec<u32> {
    let mut seen: Vec<(String, String)> = Vec::new();
    let number = |source: &WikiSource| {
        let words = (title(source), details(source, zone));
        let is_person = matches!(source.kind.as_str(), "hand" | "shared");
        let known = seen.iter().position(|seen| is_person && *seen == words);
        let at = known.unwrap_or_else(|| {
            seen.push(words);
            seen.len() - 1
        });
        at as u32 + 1
    };
    sources.iter().map(number).collect()
}

/// What to say to the hub to have it on a page for other people as well. `None` for what somebody wrote themselves.
pub fn again(source: &WikiSource) -> Option<NewWikiSource> {
    if let Some(address) = source.address.clone() {
        return Some(NewWikiSource::Web { address });
    }
    match (&source.part, source.thing) {
        (Some(part), Some(id)) => Some(NewWikiSource::Thing { source: part.clone(), id }),
        _ => (source.kind == "memo").then(|| NewWikiSource::Thing { source: "memos".into(), id: source.id }),
    }
}

/// What a website is called.
fn host(address: &str) -> &str {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    host.strip_prefix("www.").unwrap_or(host)
}

/// For a glance.
pub fn short(text: &str) -> String {
    shortened(text, LONGEST)
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    #[test]
    fn a_person_is_one_source_a_day() {
        let source = |kind: &str, by: &str, at: &str| WikiSource {
            id: Uuid::now_v7(),
            kind: kind.into(),
            title: "Contract.pdf".into(),
            part: None,
            thing: None,
            address: None,
            text: String::new(),
            by: Some(by.into()),
            at: Some(at.parse().unwrap()),
            talk: None,
            message: None,
            said_in: SaidIn::Assistant,
            outside: false,
            version: None,
        };
        let sources = [
            source("hand", "Emma", "2026-05-04T11:00:00Z"),
            source("file", "Emma", "2026-05-04T11:00:00Z"),
            source("hand", "Emma", "2026-05-04T12:00:00Z"),
            source("hand", "Leo", "2026-05-04T12:00:00Z"),
            source("hand", "Emma", "2026-05-08T12:00:00Z"),
            // Two files can have one name.
            source("file", "Emma", "2026-05-04T11:00:00Z"),
        ];
        assert_eq!(numbers(&sources, &TimeZone::UTC), [1, 2, 1, 3, 4, 5]);
    }
}
