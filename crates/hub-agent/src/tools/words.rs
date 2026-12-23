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
    let mut depth = 0;
    // The last string directly in the object, which is the name of a field once a colon follows.
    let (mut name, mut is_value) = ("", false);
    let mut at = 0;
    while let Some(byte) = json.as_bytes().get(at) {
        match byte {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth -= 1,
            b':' if depth == 1 => is_value = true,
            b',' if depth == 1 => is_value = false,
            b'"' => {
                let end = end_of_string(json, at + 1);
                let text = &json[at + 1..end.unwrap_or(json.len())];
                if depth == 1 && is_value && name == field {
                    return Some(read(text));
                }
                if depth == 1 && !is_value {
                    name = text;
                }
                at = end?;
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
}
