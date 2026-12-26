//! Who can see something: what other homes can do with it, and what people should know before they share it. Who at home
//! can see it is in [`who`](crate::who).

use hub_protocol::{
    access::{AboutToShare, Reach},
    homes::{ALBUMS, Access, CALENDARS, CONTACTS, FILES, HomeState, OtherHome, SCREENS, Sharing, THINGS, WIKI},
};

/// What another home can do, such as `Can view`.
pub fn access_words(access: Access) -> &'static str {
    match access {
        Access::Busy => "Can view busy times",
        Access::Read => "Can view",
        Access::Edit => "Can edit",
    }
}

/// What another home gets with it, for before somebody picks it.
pub fn access_means(access: Access) -> &'static str {
    match access {
        Access::Busy => "Only when you're busy, without any details",
        Access::Read => "All of it, without changing anything",
        Access::Edit => "All of it, and they can add and change things",
    }
}

/// What people should know before they share something of this part of the hub with another home.
pub fn what_comes_along(area: &str) -> &'static str {
    match area {
        CALENDARS => "They also see events you add later.",
        ALBUMS => {
            "They also see photos you add later. Locations aren't shared. \
             Their hub keeps small copies of photos they've viewed until you stop sharing."
        }
        FILES => {
            "They also see files you add later. Locations of photos aren't shared. \
             Their hub keeps small copies of photos they've viewed until you stop sharing."
        }
        SCREENS => {
            "They see the page as it is and as it changes. Events, photos, files and devices on it aren't shared."
        }
        _ => "They also see what you add later.",
    }
}

/// What the assistant hears of something in this part of the hub before others see it. `items` are the ids of all that is
/// shared at once.
pub fn about_to_share<'a>(area: &str, name: &str, items: impl Iterator<Item = &'a str>, reach: Reach) -> AboutToShare {
    let kind = match area {
        CALENDARS => "calendar",
        ALBUMS => "album",
        FILES => "file",
        CONTACTS => "contact",
        SCREENS | WIKI => "page",
        _ => "list",
    };
    AboutToShare {
        kind: kind.into(),
        text: name.into(),
        files: items.filter(|_| area == FILES).filter_map(|item| item.parse().ok()).collect(),
        reach,
        for_some: true,
        for_nobody: true,
        instead: Vec::new(),
    }
}

/// No other home can have anything of this part of the hub, so nobody is asked about them.
pub fn stays_at_home(area: &str) -> bool {
    [CONTACTS, THINGS, WIKI].contains(&area)
}

/// `Shared by Alice yesterday`. `when` is in words.
pub fn shared_since(by: Option<&str>, when: &str) -> String {
    by.map_or_else(|| format!("Shared {when}"), |by| format!("Shared by {by} {when}"))
}

/// Why a home that has nothing of it can't get it right now.
pub fn why_not_yet(home: &OtherHome, sharing: &Sharing) -> Option<&'static str> {
    match home.state {
        _ if sharing.unsupported_by.contains(&home.id) => Some("Their hub doesn't support this yet"),
        HomeState::Away { .. } => Some("Offline"),
        _ => None,
    }
}
