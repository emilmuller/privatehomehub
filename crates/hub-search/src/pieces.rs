//! Cuts what is in a thing into pieces that are about one thing each.

use crate::{Part, Thing};

/// Roughly a paragraph or two. Longer texts blur what they are about, and shorter ones do not say it.
const PIECE: usize = 1000;

/// Nobody searches for the end of something longer than a thick book.
const MOST: usize = 3000;

#[derive(Debug, PartialEq, Eq)]
pub struct Piece<'a> {
    pub part: &'a Part,
    pub text: &'a str,
}

/// Something without a text is one piece, because it still has a title.
pub fn pieces(thing: &Thing) -> Vec<Piece<'_>> {
    const NOTHING: &Part = &Part { name: None, page: None, id: None, only_words: false, text: String::new() };
    let mut all: Vec<Piece> = Vec::new();
    for part in &thing.parts {
        let mut rest = part.text.trim();
        while !rest.is_empty() && all.len() < MOST {
            let (text, after) = rest.split_at(end_of_piece(rest));
            all.push(Piece { part, text: text.trim() });
            rest = after.trim_start();
        }
    }
    if all.is_empty() {
        all.push(Piece { part: thing.parts.first().unwrap_or(NOTHING), text: "" });
    }
    all
}

/// Cuts before a heading if there is one, or else where paragraphs, lines, sentences or at least words end.
fn end_of_piece(text: &str) -> usize {
    let Some((limit, _)) = text.char_indices().nth(PIECE) else { return text.len() };
    let start = &text[..limit];
    let far_enough = |at: &usize| *at > limit / 3;
    let heading = start.match_indices("\n#").map(|(at, _)| at + 1).filter(far_enough).last();
    let gap = || {
        ["\n\n", "\n", ". ", " "].iter().find_map(|gap| start.rfind(gap).map(|at| at + gap.len()).filter(far_enough))
    };
    heading.or_else(gap).unwrap_or(limit)
}

/// What the model reads. A piece says little without what it is a piece of.
pub fn with_its_place(title: &str, within: &str, name: &str, text: &str) -> String {
    let lines = [title.trim(), within.trim(), name.trim(), text];
    lines.into_iter().filter(|line| !line.is_empty()).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Key;

    fn thing(parts: Vec<Part>) -> Thing {
        Thing {
            key: Key::new("test", uuid::Uuid::nil()),
            version: 1,
            kind: "note".into(),
            title: "Hytta".into(),
            within: String::new(),
            parts,
            at: None,
            labels: Vec::new(),
            with: Vec::new(),
        }
    }

    #[test]
    fn long_texts_are_cut_between_sentences() {
        let text = "Ærlig talt, dette er en setning. ".repeat(100);
        let thing = thing(vec![text.clone().into()]);
        let pieces: Vec<&str> = pieces(&thing).iter().map(|piece| piece.text).collect();
        assert!(pieces.len() > 3);
        assert!(pieces.iter().all(|piece| piece.starts_with("Ærlig") && piece.ends_with("setning.")));
        assert_eq!(pieces.join(" "), text.trim());
    }

    #[test]
    fn a_heading_begins_a_piece() {
        let text = format!("# Vann\n{}\n# Strøm\n{}", "Skru på vannet. ".repeat(40), "Skru på strømmen. ".repeat(40));
        let thing = thing(vec![text.into()]);
        let all = pieces(&thing);
        assert!(all[1].text.starts_with("# Strøm"), "{:?}", all[1].text);
        assert!(with_its_place(&thing.title, "", "", all[1].text).starts_with("Hytta\n# Strøm"));
    }

    #[test]
    fn a_title_is_enough() {
        assert_eq!(pieces(&thing(vec![])).len(), 1);
    }
}
