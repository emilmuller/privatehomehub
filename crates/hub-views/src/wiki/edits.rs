//! What a version of a page changed besides its text. The text shows that itself.

use hub_protocol::wiki::{AppliesTo, WikiEdit};

/// For the version history, a line for each.
pub fn besides(edit: &WikiEdit) -> Vec<String> {
    let renamed = edit.former_name.as_ref().map(|former| format!("Renamed from “{former}”"));
    let moved = edit.former_folder.as_ref().map(|former| match former.as_str() {
        "" => "Moved to a folder".to_owned(),
        former => format!("Moved from the folder “{former}”"),
    });
    let used = edit.new_use.as_ref().and_then(|new| match new {
        AppliesTo::WhenItFits => Some("Used automatically"),
        AppliesTo::WhenAsked => Some("Used only when asked"),
        AppliesTo::Never => Some("Turned off"),
        AppliesTo::Everything | AppliesTo::Topic(_) => None,
    });
    renamed.into_iter().chain(moved).chain(used.map(str::to_owned)).collect()
}

#[cfg(test)]
mod tests {
    use hub_protocol::Audience;
    use jiff::Timestamp;
    use uuid::Uuid;

    use super::*;

    #[test]
    fn it_says_what_the_text_does_not_show() {
        let edit = WikiEdit {
            of: Audience::Home,
            page: Uuid::nil(),
            name: "Weekly menu".into(),
            version: 2,
            by: Some("Anna".into()),
            why: String::new(),
            at: Timestamp::UNIX_EPOCH,
            is_gone: false,
            former_name: None,
            former_folder: None,
            new_use: None,
            changes: Vec::new(),
            more: 0,
        };
        assert!(besides(&edit).is_empty());
        let off = WikiEdit { former_name: Some("Menu".into()), new_use: Some(AppliesTo::Never), ..edit };
        assert_eq!(besides(&off), ["Renamed from “Menu”", "Turned off"]);
    }
}
