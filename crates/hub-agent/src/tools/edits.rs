//! Changing parts of a longer text without writing all of it again.

use hub_words::shortened;
use schemars::JsonSchema;
use serde::Deserialize;

use super::Failure;

#[derive(Deserialize, JsonSchema)]
pub struct Edit {
    /// Text that is there exactly once. Empty to add something at the end.
    pub old: String,
    pub new: String,
}

/// What these would put there, for whoever has to allow it.
pub fn new_parts(edits: &[Edit]) -> String {
    edits.iter().map(|edit| edit.new.as_str()).collect::<Vec<_>>().join("\n\n")
}

pub fn edited(text: &str, edits: &[Edit]) -> Result<String, Failure> {
    let mut text = text.to_owned();
    for edit in edits {
        if edit.old.is_empty() {
            text = format!("{}\n{}", text.trim_end(), edit.new);
            continue;
        }
        match text.matches(&edit.old).count() {
            1 => text = text.replacen(&edit.old, &edit.new, 1),
            0 => return Err(Failure(format!("It does not contain “{}”", shortened(&edit.old, 100)))),
            count => {
                let old = shortened(&edit.old, 100);
                return Err(Failure(format!("“{old}” is there {count} times. Give more of the text around it")));
            }
        }
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_change_exactly_one_place() {
        let edit = |old: &str, new: &str| Edit { old: old.into(), new: new.into() };
        let text = "Milk on Monday\nBread on Friday";
        let edits = [edit("Monday", "Tuesday"), edit("", "Eggs never")];
        assert_eq!(edited(text, &edits).unwrap(), "Milk on Tuesday\nBread on Friday\nEggs never");
        assert!(edited(text, &[edit(" on ", " at ")]).unwrap_err().0.contains("2 times"));
        assert!(edited(text, &[edit("Sunday", "")]).is_err());
    }
}
