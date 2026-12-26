//! Where people find what the programs of a home do. The hub says which there are, the oldest first.

use hub_protocol::{Audience, customize::page_of, screens::Screen};
use uuid::Uuid;

/// Where people find what a program does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Whereabouts {
    /// On a page of its own.
    Own(Uuid),
    /// On this page of ours, which it adds to or stands in for.
    Page(String),
    /// Nowhere, it works in the background.
    Background,
}

/// Those that have a page of their own.
pub fn with_page(all: &[Screen]) -> impl Iterator<Item = &Screen> {
    all.iter().filter(|screen| has_page(screen))
}

fn has_page(screen: &Screen) -> bool {
    screen.page && screen.replaces.is_none()
}

/// Where to find this one. One that is not known yet is on its way, so it gets its own page.
pub fn whereabouts(all: &[Screen], id: Uuid) -> Whereabouts {
    all.iter().find(|screen| screen.has(id)).map_or(Whereabouts::Own(id), of)
}

/// Where to find the one that people know by this name. One with a page of its own comes first.
pub fn called(all: &[Screen], name: &str) -> Option<Whereabouts> {
    let name = name.to_lowercase();
    let named = || all.iter().filter(|screen| screen.element.is_none() && screen.name.to_lowercase() == name);
    named().find(|screen| has_page(screen)).or_else(|| named().next()).map(of)
}

/// The one that stands in for a page of ours. What somebody has chosen for themselves comes first.
pub fn instead_of<'a>(all: &'a [Screen], page: &str) -> Option<&'a Screen> {
    let standing_in = || all.iter().filter(|screen| screen.replaces.as_deref() == Some(page));
    let of = |wanted: fn(Audience) -> bool| standing_in().find(|screen| wanted(screen.audience));
    of(|audience| audience == Audience::Private)
        .or_else(|| of(|audience| audience != Audience::Home))
        .or_else(|| standing_in().next())
}

/// The programs that add something there.
pub fn adding_to(all: &[Screen], spot: &str) -> Vec<Uuid> {
    let adds = all.iter().flat_map(|screen| &screen.adds);
    adds.filter(|addition| addition.spot == spot).map(|addition| addition.from).collect()
}

fn of(screen: &Screen) -> Whereabouts {
    match (&screen.replaces, screen.page, screen.adds.first()) {
        (Some(page), _, _) => Whereabouts::Page(page.clone()),
        (None, true, _) => Whereabouts::Own(screen.id),
        (None, false, Some(addition)) => Whereabouts::Page(page_of(&addition.spot).to_owned()),
        (None, false, None) => Whereabouts::Background,
    }
}
