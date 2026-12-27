//! The homes that this one is connected with: how they are, and how what is sent gets there.

use std::collections::HashMap;

use hub_protocol::{
    Person,
    homes::{ALBUMS, Access, CALENDARS, FILES, Feature, HomeState, OtherHome, Way},
};
use hub_words::Region;
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::sharing::access_words;

/// The areas in which a home can see things, or change them too.
pub const SHARED_ANY_WAY: [&str; 3] = [CALENDARS, ALBUMS, FILES];

pub fn state(home: &OtherHome, now: &ZonedDateTime, region: &Region) -> String {
    match home.state {
        _ if home.needs_update => "Can't connect. Your hub and theirs need compatible versions. Update both".into(),
        HomeState::Here => "Online".into(),
        HomeState::Away { since: Some(since) } => format!("Last seen {}", region.ago(since, now)),
        HomeState::Away { since: None } => "Offline".into(),
        HomeState::Ended { at } => format!("They disconnected {}. Nothing is shared any more", region.ago(at, now)),
    }
}

/// How what is sent gets there, and who could read it on the way: lines with their names.
pub fn connection(home: &OtherHome) -> Vec<(&'static str, Vec<String>)> {
    let way = match &home.way {
        Some(Way::Direct) => vec!["Direct, from your hub to theirs".to_owned()],
        Some(Way::Relay { host }) => vec![
            format!("Through the relay server {host}, because there's no direct connection right now"),
            "The relay server can't read anything".to_owned(),
        ],
        None => vec!["Offline. The hub reconnects automatically".to_owned()],
    };
    let runs = home.software.iter().map(|software| format!("{} {}", software.name, software.version));
    let from = home.software.iter().filter_map(|software| software.source.clone());
    vec![
        ("Connection", way),
        ("Their hub", runs.chain(from).collect()),
        (
            "Encryption",
            vec![
                "TLS 1.3, X25519 with ML-KEM-768. Both hubs prove who they are with an ML-DSA-65 key".into(),
                "Messages and calls are also end-to-end encrypted between devices".into(),
            ],
        ),
        ("Location", vec!["Removed from photos and videos before they're sent".into()]),
        ("History", vec!["Settings › Activity shows what was sent and when".into()]),
    ]
}

/// What homes can do with each other. What this app has never heard of brings its own name.
pub fn feature(feature: &Feature) -> String {
    let known = || area(&feature.name).map(|(_, name)| name.to_owned());
    feature.title.clone().or_else(known).unwrap_or_else(|| feature.name.clone())
}

/// What a part of the hub is called that homes share something of, with the name of its icon in `hub-icons`. `None` for
/// what only another version of the hub has.
pub fn area(id: &str) -> Option<(&'static str, &'static str)> {
    Some(match id {
        "people" => ("people", "People"),
        "talk" => ("comment", "Comments"),
        "calls" => ("call", "Calls"),
        "guests" => ("link", "Meeting links"),
        "calendar" | "calendars" => ("calendar", "Calendar"),
        "photos" => ("photos", "Photos"),
        "files" => ("folder", "Files"),
        "screens" => ("screen", "Page"),
        "posts" => ("posts", "Posts"),
        "chats" | "messages" => ("messages", "Messages"),
        _ => return None,
    })
}

/// What a home can do, for the middle of a line about something that it can use.
pub fn how(area: &str, access: Access) -> String {
    match SHARED_ANY_WAY.contains(&area) {
        true => format!(", {}", access_words(access).to_lowercase()),
        false => String::new(),
    }
}

/// The names of those that see something of this home, as far as whoever is signed in may know.
pub fn who_see<'a>(homes: &'a [OtherHome], area: &str, item: Uuid) -> impl Iterator<Item = &'a str> {
    let item = item.to_string();
    let sees = move |home: &&OtherHome| home.shares.iter().any(|share| share.area == area && share.item == item);
    homes.iter().filter(sees).map(|home| home.name.as_str())
}

/// Whoever goes by a name at home, for what the AI writes about the family. Nobody when it can be several.
///
/// Everything else knows people by their id, because somebody in another home may have the same name.
pub fn by_name(people: &[Person]) -> impl Fn(&str) -> Option<Uuid> + use<> {
    // Nobody in particular has a name that is here without an id.
    let mut whole: HashMap<String, Option<Uuid>> = HashMap::new();
    let mut first: HashMap<String, Option<Uuid>> = HashMap::new();
    for person in people {
        let name = person.name.to_lowercase();
        if let Some(name) = name.split_whitespace().next() {
            first.entry(name.to_owned()).and_modify(|known| *known = None).or_insert(Some(person.id));
        }
        whole.entry(name).and_modify(|known| *known = None).or_insert(Some(person.id));
    }
    move |name| {
        let name = name.trim().to_lowercase();
        whole.get(&name).copied().flatten().or_else(|| first.get(&name).copied().flatten())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_only_count_when_they_can_be_one_person() {
        let person = |id, name: &str| Person { id: Uuid::from_u128(id), name: name.into() };
        let home = [person(1, "Bob Berg"), person(2, "Alice Berg"), person(3, "Alice Dahl"), person(4, "Leo")];
        let known = by_name(&home);
        let called = |name| known(name).map(|id| id.as_u128());
        assert_eq!([called("bob"), called("Alice Dahl"), called("Leo")], [Some(1), Some(3), Some(4)]);
        assert_eq!([called("Alice"), called("Berg"), called("")], [None, None, None]);
    }

    #[test]
    fn what_a_home_can_do_is_only_said_where_it_can_be_more_than_one_thing() {
        assert_eq!(how(CALENDARS, Access::Busy), ", can view busy times");
        assert_eq!(how("posts", Access::Read), "");
        let new = Feature { name: "chess".into(), title: Some("Chess".into()), ..Feature::default() };
        assert_eq!(feature(&new), "Chess");
        assert_eq!(feature(&Feature { title: None, ..new }), "chess");
    }
}
