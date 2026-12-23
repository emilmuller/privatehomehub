//! Formulas in Markdown. People and AIs write them in several ways, and some of what looks like one is about money.

use std::borrow::Cow;

/// Whether what stands between two dollar signs is a formula, and not "$5 and $10". `after` is what follows.
pub fn is_formula(inside: &str, after: &str) -> bool {
    let is_tight = !inside.is_empty() && inside.trim() == inside;
    is_tight && !after.starts_with(|next: char| next.is_ascii_digit())
}

/// Writes every formula with dollar signs, which is the way that Markdown knows. Code stays as it is.
pub fn ready(text: &str) -> Cow<'_, str> {
    if !text.contains("\\(") && !text.contains("\\[") && !text.contains("$$") {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + 16);
    let mut fence: Option<&str> = None;
    let mut is_apart = false;
    for line in text.split_inclusive('\n') {
        let words = line.trim();
        if let Some(open) = fence {
            if words.starts_with(open) && words.trim_start_matches(&open[..1]).is_empty() {
                fence = None;
            }
            out.push_str(line);
            continue;
        }
        if !is_apart && let Some(mark) = ["```", "~~~"].into_iter().find(|mark| words.starts_with(mark)) {
            fence = Some(mark);
            out.push_str(line);
            continue;
        }
        let indent = &line[..line.len() - line.trim_start().len()];
        let end = if line.ends_with('\n') { "\n" } else { "" };
        if is_apart {
            // Until it is closed, by either sign.
            match words.strip_suffix("\\]").or_else(|| words.strip_suffix("$$")) {
                Some(last) => {
                    is_apart = false;
                    if !last.trim().is_empty() {
                        out.push_str(&format!("{indent}{}\n", last.trim()));
                    }
                    out.push_str(&format!("{indent}$${end}"));
                }
                None => out.push_str(line),
            }
            continue;
        }
        if let Some((first, close)) = words
            .strip_prefix("\\[")
            .map(|first| (first, "\\]"))
            .or_else(|| words.strip_prefix("$$").map(|first| (first, "$$")))
        {
            match first.split_once(close) {
                Some((whole, "")) if !whole.trim().is_empty() => {
                    out.push_str(&format!("{indent}$$\n{indent}{}\n{indent}$${end}", whole.trim()));
                    continue;
                }
                None => {
                    is_apart = true;
                    out.push_str(&format!("{indent}$$\n"));
                    if !first.trim().is_empty() {
                        out.push_str(&format!("{indent}{}{end}", first.trim()));
                    }
                    continue;
                }
                Some(_) => {}
            }
        }
        in_line(line, &mut out);
    }
    Cow::Owned(out)
}

/// The formulas in the middle of a line.
fn in_line(line: &str, out: &mut String) {
    let mut is_code = false;
    let mut rest = line;
    while let Some(next) = rest.chars().next() {
        if next == '`' {
            is_code = !is_code;
        } else if !is_code
            && let Some((close, inside)) = match rest.get(..2) {
                Some("\\(") => Some(("\\)", &rest[2..])),
                Some("\\[") => Some(("\\]", &rest[2..])),
                _ => None,
            }
            && let Some((formula, after)) = inside.split_once(close)
            && !formula.trim().is_empty()
        {
            out.push_str(&format!("${}$", formula.trim()));
            rest = after;
            continue;
        }
        out.push(next);
        rest = &rest[next.len_utf8()..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_is_not_a_formula() {
        assert!(!is_formula("5 and ", "10 more"));
        assert!(!is_formula("5-", "10"));
        assert!(is_formula("x^2", " is"));
        assert!(is_formula("5", "."));
    }

    #[test]
    fn all_ways_to_write_a_formula_become_one() {
        assert_eq!(ready("So \\(a+b\\) and `\\(code\\)`."), "So $a+b$ and `\\(code\\)`.");
        assert_eq!(ready("$$E=mc^2$$\n"), "$$\nE=mc^2\n$$\n");
        assert_eq!(ready("\\[ a \\]"), "$$\na\n$$");
        assert_eq!(ready("Then:\n\\[\na = b\n\\]\nDone"), "Then:\n$$\na = b\n$$\nDone");
        assert_eq!(ready("$$\na\n$$\nb"), "$$\na\n$$\nb");
        assert_eq!(ready("$$a\n+b$$\nc"), "$$\na\n+b\n$$\nc");
        assert_eq!(ready("```\n$$x$$\n\\[y\\]\n```\n\\(z\\)"), "```\n$$x$$\n\\[y\\]\n```\n$z$");
        assert_eq!(ready("Nothing (here) [at all]"), "Nothing (here) [at all]");
    }
}
