//! What people look up on a page and copy, such as the number in `- **Registration:** AB 12345`.

use hub_protocol::wiki::{LinePart, WikiLine, WikiPage, WikiValueNow};

/// More letters before the colon are the beginning of a sentence.
const LONGEST: usize = 40;

/// What it is, and what somebody copies. `None` for a line in other words.
pub fn detail(page: &WikiPage, line: &WikiLine) -> Option<(String, String)> {
    let mut words = String::new();
    for part in page.parts(line) {
        words += match part {
            LinePart::Text(text) => text,
            LinePart::Link { words, .. } => words,
            LinePart::Value { is: Some(WikiValueNow::Text(now)), .. } => now,
            // Nobody wants to paste an error.
            LinePart::Value { .. } => return None,
        };
    }
    let words = words.trim();
    let words = ["- ", "* ", "+ "].iter().find_map(|mark| words.strip_prefix(mark)).unwrap_or(words);
    let (label, value) = words.split_once(':')?;
    // Without a space it is a time or an address.
    let is_apart = value.trim_start_matches('*').starts_with(' ');
    let (label, value) = (unmarked(label), unmarked(value));
    let is_label = label.chars().count() <= LONGEST && label.starts_with(char::is_alphanumeric);
    (is_apart && is_label && !label.contains(['|', '.']) && !value.is_empty()).then_some((label, value))
}

/// Without the signs that make letters bold or into code.
fn unmarked(words: &str) -> String {
    let mut plain = String::with_capacity(words.len());
    let mut letters = words.chars();
    while let Some(letter) = letters.next() {
        match letter {
            '*' | '`' => {}
            '\\' => plain.extend(letters.next()),
            other => plain.push(other),
        }
    }
    plain.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::{super::tests::page, detail};

    #[test]
    fn a_number_can_be_copied_without_what_it_is() {
        let of = |text: &str| {
            let page = page(&[(text, &[1], None)]);
            detail(&page, &page.lines[0]).map(|(label, value)| format!("{label} | {value}"))
        };
        assert_eq!(of("- **Registration:** AB 12345").as_deref(), Some("Registration | AB 12345"));
        assert_eq!(of("- **Boiler model**: `CGB-2 20`").as_deref(), Some("Boiler model | CGB-2 20"));
        assert_eq!(of("Tyres: 205/55 R16, summer: 2.3 bar").as_deref(), Some("Tyres | 205/55 R16, summer: 2.3 bar"));
        for other in [
            "- Emma swims at 17:30",
            "It opens at 9. Note: not on Mondays",
            "| a: | b |",
            "- **Allergies:**",
            "- [ ] Buy: milk",
        ] {
            assert_eq!(of(other), None, "{other}");
        }
    }
}
