//! What the AI says inside of a call, while it is still writing the call.
//!
//! Some models end what they say before a call as a mere note on their work, of which only a summary arrives. Words that
//! belong to the answer therefore go into the call itself, and nobody should wait for the rest of it to read them.

/// The words in `answer` of a call that arrives bit by bit.
#[derive(Default)]
pub struct Words {
    json: String,
    /// Bytes of the words that were told already.
    told: usize,
}

impl Words {
    /// What this bit adds to the words.
    pub fn hear(&mut self, bit: &str) -> Option<String> {
        self.json.push_str(bit);
        let words = beginning(&self.json, super::piece::ANSWER)?;
        let new = words.get(self.told..).filter(|new| !new.is_empty())?.to_owned();
        self.told = words.len();
        Some(new)
    }
}

/// The text of a field as far as it is there, in an object that may not be complete.
fn beginning(json: &str, field: &str) -> Option<String> {
    let text = value(json, field)?.strip_prefix('"')?;
    Some(read(&text[..end_of_string(text, 0).unwrap_or(text.len())]))
}

/// Whether there is something in a field with a text or a list, in an object that may not be complete.
pub fn has_begun(json: &str, field: &str) -> bool {
    let Some(value) = value(json, field) else { return false };
    let (text, list) = (value.strip_prefix('"'), value.strip_prefix('['));
    let first = text.or(list).and_then(|inside| inside.trim_start().chars().next());
    first.is_some_and(|first| !(text.is_some() && first == '"' || list.is_some() && first == ']'))
}

/// Everything from the value of a field on.
fn value<'a>(json: &'a str, field: &str) -> Option<&'a str> {
    let mut depth = 0;
    // The last string directly in the object, which is the name of a field once a colon follows.
    let (mut name, mut is_value) = ("", false);
    let mut at = 0;
    while let Some(byte) = json.as_bytes().get(at) {
        match byte {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth -= 1,
            b':' if depth == 1 && !is_value && name == field => return Some(json[at + 1..].trim_start()),
            b':' if depth == 1 => is_value = true,
            b',' if depth == 1 => is_value = false,
            b'"' => {
                let end = end_of_string(json, at + 1)?;
                if depth == 1 && !is_value {
                    name = &json[at + 1..end];
                }
                at = end;
            }
            _ => {}
        }
        at += 1;
    }
    None
}

fn end_of_string(json: &str, start: usize) -> Option<usize> {
    let mut is_escaped = false;
    json[start..]
        .bytes()
        .position(|byte| {
            let is_end = byte == b'"' && !is_escaped;
            is_escaped = byte == b'\\' && !is_escaped;
            is_end
        })
        .map(|length| start + length)
}

/// Leaves out a character at the end that is only half there.
fn read(text: &str) -> String {
    let whole = |text: &str| serde_json::from_str(&format!("\"{text}\"")).ok();
    // The longest are two halves of an emoji, with six letters each.
    let cuts = std::iter::once(text.len()).chain(text.rmatch_indices('\\').take(3).map(|(at, _)| at));
    cuts.filter_map(|end| whole(&text[..end])).next().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_come_out_as_they_are_written() {
        let answer = "Two “things”:\n- a \\ and \"b\" 🎁\n{\"answer\": \"no\"}";
        let call = serde_json::json!({ "a": { "answer": "not this" }, "b": ["answer"], "answer": answer, "code": "x" });
        // As other programs write it, too.
        for json in [call.to_string(), call.to_string().replace('🎁', "\\ud83c\\udf81").replace(':', " : ")] {
            let answer = if json.contains(" : ") { answer.replace(':', " : ") } else { answer.into() };
            let mut words = Words::default();
            let bits: Vec<_> = json.chars().filter_map(|bit| words.hear(&bit.to_string())).collect();
            assert_eq!(bits.concat(), answer);
            assert!(bits.len() > 20);
        }
        assert_eq!(Words::default().hear("{\"title\": \"x\"}"), None);
    }

    #[test]
    fn a_field_has_begun_with_its_first_sign() {
        let begun = |json| has_begun(json, "code");
        assert!(begun("{\"name\": \"code\", \"code\": \"r") && begun("{\"code\":[{") && begun("{\"code\": \"x\"}"));
        for json in
            ["", "{\"code", "{\"code\": ", "{\"code\": \"", "{\"code\": \"\"}", "{\"code\": null}", "{\"code\": []}"]
        {
            assert!(!begun(json), "{json}");
        }
        assert!(!begun("{\"a\": {\"code\": \"x\"}, \"b\": \"code\"}"));
    }
}
