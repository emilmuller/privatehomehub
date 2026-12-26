//! What several of the screens say.

use hub_app::words::{ago, many};
use hub_client::protocol::wiki::{WikiChange, WikiEdit};
use jiff::Timestamp;

/// Who changed something, and when. Nobody means that the assistant did.
pub fn edited(by: Option<&str>, at: Timestamp) -> String {
    match by {
        Some(by) => format!("Edited by {by} {}", ago(at)),
        None => format!("Updated automatically {}", ago(at)),
    }
}

/// Who made a change.
pub fn who(edit: &WikiEdit) -> String {
    edit.by.clone().unwrap_or_else(|| "Automatic".into())
}

fn change(WikiChange { before, after }: &WikiChange) -> String {
    match (before, after) {
        (Some(before), Some(after)) => format!("Changed “{before}” to “{after}”"),
        (None, Some(after)) => format!("Added “{after}”"),
        (Some(before), None) => format!("Removed “{before}”"),
        (None, None) => String::new(),
    }
}

/// What was done to the page itself and not to what it says.
fn cover(edit: &WikiEdit) -> impl Iterator<Item = String> {
    let renamed = edit.former_name.as_ref().map(|name| format!("Renamed from “{name}”"));
    let moved = edit.former_folder.as_ref().map(|folder| match folder.as_str() {
        "" => "Moved to a folder".into(),
        folder => format!("Moved from {}", path(folder)),
    });
    renamed.into_iter().chain(moved)
}

/// What an edit changed, in one sentence.
pub fn changed(edit: &WikiEdit) -> String {
    if edit.is_gone {
        return "Deleted".into();
    }
    let mut all = cover(edit).chain(edit.changes.iter().map(change));
    let Some(first) = all.next() else { return "Edited".into() };
    match all.count() + edit.more as usize {
        0 => first,
        others => format!("{first} and {}", many(others, "other change", "other changes")),
    }
}

/// The same with more than the first of its changes, one below the other.
pub fn in_full(edit: &WikiEdit) -> String {
    let mut all: Vec<String> = cover(edit).chain(edit.changes.iter().map(change)).collect();
    if edit.more > 0 {
        all.push(format!("And {}", many(edit.more as usize, "other change", "other changes")));
    }
    if all.is_empty() { "Edited".into() } else { all.join("\n") }
}

/// `House/Kitchen` the way people read it.
pub fn path(folder: &str) -> String {
    folder.replace('/', " / ")
}

#[cfg(test)]
mod tests {
    use hub_client::protocol::Audience;
    use uuid::Uuid;

    use super::*;

    #[test]
    fn a_change_is_a_sentence() {
        let line = |before: Option<&str>, after: Option<&str>| WikiChange {
            before: before.map(str::to_owned),
            after: after.map(str::to_owned),
        };
        let edit = WikiEdit {
            of: Audience::Home,
            page: Uuid::nil(),
            name: "Emma".into(),
            version: 2,
            by: Some("Bob".into()),
            why: String::new(),
            at: Timestamp::UNIX_EPOCH,
            is_gone: false,
            former_name: None,
            former_folder: None,
            changes: vec![],
            more: 0,
        };
        assert_eq!((changed(&edit), in_full(&edit)), ("Edited".into(), "Edited".into()));
        let edit = WikiEdit { changes: vec![line(Some("Shoes: 38"), Some("Shoes: 39"))], ..edit };
        assert_eq!(changed(&edit), "Changed “Shoes: 38” to “Shoes: 39”");
        let edit = WikiEdit { former_name: Some("Em".into()), more: 2, ..edit };
        assert_eq!(changed(&edit), "Renamed from “Em” and 3 other changes");
        assert_eq!(in_full(&edit), "Renamed from “Em”\nChanged “Shoes: 38” to “Shoes: 39”\nAnd 2 other changes");
        assert_eq!(changed(&WikiEdit { is_gone: true, ..edit }), "Deleted");
    }
}
