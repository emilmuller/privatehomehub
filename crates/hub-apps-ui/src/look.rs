//! How apps and what they may do look, wherever they appear.

use hub_client::protocol::apps::{Access, Allowed, AreaInfo};
use hub_ui::Icon;

pub fn icon_of(area: &str) -> Icon {
    match area {
        "calendar" => Icon::Calendar,
        "files" => Icon::Photos,
        "ai" => Icon::Assistant,
        "people" => Icon::People,
        _ => Icon::Link,
    }
}

/// What an app may do, one after the other.
pub fn permissions(allowed: &Allowed, areas: &[AreaInfo]) -> impl Iterator<Item = String> {
    let known = areas.iter().filter_map(|area| Some((area, allowed.areas.get(&area.id)?)));
    let words = known.map(|(area, access)| match (access, area.can_write) {
        (Access::Write, _) => format!("{}: can edit", area.name),
        (Access::Read, true) => format!("{}: read-only", area.name),
        (Access::Read, false) => area.name.clone(),
    });
    words.chain(allowed.private.then(|| "Private items".into()))
}
