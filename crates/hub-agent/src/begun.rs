//! What can still be used of a call that was cut off in the middle, because the answer became too long.

use hub_protocol::ai::computer::NewFile;
use serde_json::{Value, json};

/// The most signs that one sign takes up in JSON: two halves such as `\ud83d`.
const LONGEST_SIGN: usize = 12;

/// The field with which the hub marks such a call. Models do not know it.
pub const UNFINISHED: &str = "unfinished";

/// The same call with what was written so far, if that is worth something: the beginning of a file that is written.
/// Everything else would do something other than what was meant.
pub fn usable(name: &str, input: &str) -> Option<Value> {
    if name != "write_file" {
        return None;
    }
    let mut file: NewFile = serde_json::from_value(ended(input)?).ok()?;
    // When the path came last, it is what was cut off.
    let is_whole = |path: &str| input.contains(&json!(path).to_string());
    let end = file.text.rfind('\n')?;
    file.text.truncate(file.text[..end].trim_end().len());
    if file.text.is_empty() || !is_whole(&file.path) {
        return None;
    }
    file.text.push('\n');
    file.unfinished = true;
    serde_json::to_value(file).ok()
}

/// Reads an object that ends in the middle of a text.
fn ended(input: &str) -> Option<Value> {
    let ends = input.char_indices().rev().map(|(at, _)| at).take(LONGEST_SIGN);
    std::iter::once(input.len())
        .chain(ends)
        .find_map(|end| serde_json::from_str(&format!("{}\"}}", &input[..end])).ok())
        .filter(Value::is_object)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_beginning_of_a_file_is_kept() {
        let whole = json!({ "path": "a/b.html", "text": "<p>\n  “Hi” \u{1f382}\n\n</p>\n" }).to_string();
        let whole = whole.replace('\u{1f382}', "\\ud83c\\udf82");
        let file = |text: &str| Some(json!({ "path": "a/b.html", "text": text, "unfinished": true }));
        let cut = |after: &str| usable("write_file", &whole[..whole.find(after).unwrap() + after.len()]);
        assert_eq!(cut("<p>"), None);
        assert_eq!(cut("<p>\\"), None);
        for end in ["<p>\\n", "Hi", "\\ud8", "\\ud83c", "\\ud83c\\udf8", "\\udf82"] {
            assert_eq!(cut(end), file("<p>\n"), "{end}");
        }
        assert_eq!(cut("</p>"), file("<p>\n  “Hi” \u{1f382}\n"));
        assert_eq!(cut("b.ht"), None);
        assert_eq!(usable("run_command", r#"{"command":"rm -r a\n"#), None);
        assert_eq!(usable("write_file", r#"{"text":"a\nb\n","path":"src/ma"#), None);
        assert_eq!(usable("write_file", ""), None);
    }
}
