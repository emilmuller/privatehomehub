//! What belongs to which app, for whoever only wants to see what happened there.

use hub_home::PartOf;
use hub_protocol::{activity::Area, changes::Change};

/// What the rows, the things and the lines of an app are called.
const fn part(
    kinds: &'static [&'static str],
    tables: &'static [&'static str],
    keys: &'static [&'static str],
) -> PartOf {
    PartOf { kinds, tables, keys }
}

/// `kinds` are those in `entities` and in [`Change::things`], `tables` are others that have rows of it, and `keys` are how
/// the keys of its [entries](hub_home::Entry) begin.
pub fn part_of(area: Area) -> PartOf {
    match area {
        Area::Calendar => part(
            &["event", "calendar"],
            &["events", "calendars", "connected_calendars", "connected_events", "followed_calendars"],
            &["calendar"],
        ),
        Area::ToDo => part(&["task", "list"], &["to_dos"], &[]),
        Area::People => part(
            &["person", "organization"],
            &["people", "organizations", "people_details", "organizations_details"],
            &[],
        ),
        Area::Mail => part(&["mail", "rule", "label", "template"], &[], &["mail"]),
        Area::Files => part(
            &["file", "folder", "album", "photo", "video", "paper"],
            &["papers"],
            &["photo", "faces", "check-files", "trash", "letter"],
        ),
        Area::Posts => part(&["post", "comment", "note"], &[], &["wall"]),
        Area::Wiki => part(&["wiki", "memo"], &[], &[]),
        Area::Assistant => part(&["instructions", "skill"], &[], &[]),
        Area::SmartHome => part(
            &["automation", "device", "appliance", "room", "floor"],
            &[
                "house_automations",
                "house_rooms",
                "house_floors",
                "house_places",
                "house_appliances",
                "house_parts",
            ],
            &[],
        ),
        Area::App => part(&["app menu"], &["screens", "customizations", "elements"], &["home page"]),
    }
}

/// Whether anything that it changed belongs to the app.
pub fn is_in(change: &Change, part: &PartOf) -> bool {
    change.things.iter().any(|thing| part.kinds.contains(&&*thing.kind))
}
