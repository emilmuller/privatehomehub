//! Which parts of a text are formatted, and which of its characters only say so.

use std::ops::Range;

use markdown::mdast::Node;

use crate::rules;

/// How a part of a text looks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Look {
    pub bold: bool,
    pub italic: bool,
    pub struck: bool,
    pub link: bool,
    pub quote: bool,
    /// It is one of the characters that say how the others look.
    pub sign: bool,
    /// Together with `sign`: it begins a line of a list or a quote, so it means something by itself.
    pub block: bool,
}

/// A part of a text that looks different, in bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    pub range: Range<usize>,
    pub look: Look,
}

/// Where something was added to a text: from this place of the new one on, everything is so much further back.
type Shifts = Vec<(usize, usize)>;

/// The number that a line of a list begins with, or nothing for a bullet, and where its words begin.
pub(crate) fn list_sign(line: &str) -> Option<(Option<u32>, usize)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    let rest = &line[indent..];
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let (number, sign) = match digits {
        0 if rest.starts_with(['-', '*', '+']) => (None, 1),
        1..=6 if rest[digits..].starts_with(['.', ')']) => (rest[..digits].parse().ok(), digits + 1),
        _ => return None,
    };
    rest[sign..].starts_with(' ').then_some((number, indent + sign + 1))
}

pub(crate) fn quote_sign(line: &str) -> Option<usize> {
    let end = line.strip_prefix('>')?;
    Some(if end.starts_with(' ') { 2 } else { 1 })
}

/// The text as Markdown has to have it so that it means what somebody wrote: lines end where they do, what comes after a
/// list or a quote is not in it, and only what this crate knows is a sign.
pub(crate) fn ready(text: &str) -> (String, Shifts) {
    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        Empty,
        Words,
        List(Option<u32>),
        Quote,
    }

    let mut out = String::with_capacity(text.len() + 32);
    let mut shifts = Shifts::new();
    let mut added = 0;
    let mut add = |out: &mut String, what: &str| {
        out.push_str(what);
        added += what.len();
        shifts.push((out.len(), added));
    };
    let mut before = Kind::Empty;
    let lines: Vec<&str> = text.split('\n').collect();
    for (at, line) in lines.iter().enumerate() {
        let kind = match (list_sign(line), quote_sign(line)) {
            _ if line.trim().is_empty() => Kind::Empty,
            (_, Some(_)) => Kind::Quote,
            (Some((None, _)), _) => Kind::List(None),
            // "24. December" is a day, and "2." is only a list after "1.".
            (Some((Some(number), _)), _) if number == 1 || before == Kind::List(Some(number.wrapping_sub(1))) => {
                Kind::List(Some(number))
            }
            // What is further in belongs to the line of the list above it.
            _ if matches!(before, Kind::List(_)) && line.starts_with("  ") => before,
            _ => Kind::Words,
        };
        // Otherwise it would go on.
        if matches!((before, kind), (Kind::List(_) | Kind::Quote, Kind::Words) | (Kind::Quote, Kind::List(_))) {
            add(&mut out, "\n");
        }
        let is_day = kind == Kind::Words && list_sign(line).is_some_and(|(number, _)| number.is_some());
        let mut rest = *line;
        if is_day {
            let digits = line.find(['.', ')']).unwrap_or(0);
            out.push_str(&line[..digits]);
            add(&mut out, "\\");
            rest = &line[digits..];
        }
        for part in rest.split_inclusive('\\') {
            match part.strip_suffix('\\') {
                Some(part) => {
                    out.push_str(part);
                    add(&mut out, "\\");
                    out.push('\\');
                }
                None => out.push_str(part),
            }
        }
        let next = lines.get(at + 1);
        if kind != Kind::Empty && next.is_some_and(|next| !next.trim().is_empty()) {
            add(&mut out, "  ");
        }
        if next.is_some() {
            out.push('\n');
        }
        before = kind;
    }
    (out, shifts)
}

/// Where a place of the text from [`ready`] was before.
fn before(shifts: &Shifts, at: usize) -> usize {
    let known = shifts.partition_point(|(from, _)| *from <= at);
    let added = known.checked_sub(1).map_or(0, |last| shifts[last].1);
    // Inside of what was added is where it was added.
    let next = shifts.get(known).map_or(usize::MAX, |(from, all)| from - all);
    (at - added).min(next)
}

/// Every part of a text that looks different, from the first to the last. They never overlap.
pub fn looks(text: &str) -> Vec<Piece> {
    let (ready, shifts) = ready(text);
    let Ok(root) = markdown::to_mdast(&ready, &rules()) else { return vec![] };
    let mut found = Vec::new();
    find(&root, &mut |range: Range<usize>, look| {
        let range = before(&shifts, range.start)..before(&shifts, range.end);
        if !range.is_empty() {
            found.push(Piece { range, look });
        }
    });
    // The signs at the beginning of lines.
    let mut start = 0;
    for line in text.split('\n') {
        let is_in = |look: fn(&Look) -> bool, at: usize, found: &[Piece]| {
            found.iter().any(|piece| look(&piece.look) && piece.range.contains(&at))
        };
        let sign = match (list_sign(line), quote_sign(line)) {
            (_, Some(end)) if is_in(|look| look.quote, start, &found) => Some(0..end),
            (Some((_, end)), _) => {
                let begin = line.len() - line.trim_start_matches(' ').len();
                is_in(|look| look.block, start + begin, &found).then_some(begin..end)
            }
            _ => None,
        };
        if let Some(sign) = sign {
            let look = Look { sign: true, block: true, ..Look::default() };
            found.push(Piece { range: start + sign.start..start + sign.end, look });
        }
        start += line.len() + 1;
    }
    flat(&found)
}

/// Words that lead somewhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Everything that belongs to it, in bytes.
    pub range: Range<usize>,
    pub words: String,
    pub address: String,
}

/// The link that is at this place of a text.
pub fn link_at(text: &str, at: usize) -> Option<Link> {
    fn all<'a>(node: &'a Node, found: &mut Vec<&'a markdown::mdast::Link>) {
        if let Node::Link(link) = node {
            found.push(link);
        }
        for child in node.children().into_iter().flatten() {
            all(child, found);
        }
    }

    let (ready, shifts) = ready(text);
    let root = markdown::to_mdast(&ready, &rules()).ok()?;
    let mut found = Vec::new();
    all(&root, &mut found);
    found.into_iter().find_map(|link| {
        let place = link.position.as_ref()?;
        let range = before(&shifts, place.start.offset)..before(&shifts, place.end.offset);
        let words = link.children.iter().map(ToString::to_string).collect();
        (range.start <= at && at <= range.end).then(|| Link { range, words, address: link.url.clone() })
    })
}

/// Lists are told as `block` without `sign`, which nobody sees in the end.
fn find(node: &Node, tell: &mut impl FnMut(Range<usize>, Look)) {
    let Some(place) = node.position() else { return };
    let (start, end) = (place.start.offset, place.end.offset);
    let look = match node {
        Node::Strong(_) => Look { bold: true, ..Look::default() },
        Node::Emphasis(_) => Look { italic: true, ..Look::default() },
        Node::Delete(_) => Look { struck: true, ..Look::default() },
        Node::Link(_) => Look { link: true, ..Look::default() },
        Node::Blockquote(_) => Look { quote: true, ..Look::default() },
        Node::ListItem(_) => Look { block: true, ..Look::default() },
        _ => Look::default(),
    };
    if look != Look::default() {
        tell(start..end, look);
    }
    let children = node.children().map_or(&[][..], Vec::as_slice);
    if matches!(node, Node::Strong(_) | Node::Emphasis(_) | Node::Delete(_) | Node::Link(_)) {
        let first = children.first().and_then(Node::position);
        if let (Some(first), Some(last)) = (first, children.last().and_then(Node::position)) {
            let sign = Look { sign: true, ..Look::default() };
            tell(start..first.start.offset, sign);
            tell(last.end.offset..end, sign);
        }
    }
    for child in children {
        find(child, tell);
    }
}

/// Without overlaps: each part looks like everything it is in.
fn flat(found: &[Piece]) -> Vec<Piece> {
    let mut edges: Vec<usize> = found.iter().flat_map(|piece| [piece.range.start, piece.range.end]).collect();
    edges.sort_unstable();
    edges.dedup();
    let mut pieces: Vec<Piece> = Vec::new();
    for edge in edges.windows(2) {
        let range = edge[0]..edge[1];
        let mut look = Look::default();
        for piece in found.iter().filter(|piece| piece.range.start <= range.start && piece.range.end >= range.end) {
            let one = piece.look;
            look.bold |= one.bold;
            look.italic |= one.italic;
            look.struck |= one.struck;
            look.link |= one.link;
            look.quote |= one.quote;
            look.sign |= one.sign;
            look.block |= one.sign && one.block;
        }
        if look != Look::default() {
            pieces.push(Piece { range, look });
        }
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(text: &str) -> Vec<(&str, String)> {
        let name = |look: Look| {
            let all = [
                (look.bold, "bold"),
                (look.italic, "italic"),
                (look.struck, "struck"),
                (look.link, "link"),
                (look.quote, "quote"),
                (look.sign, "sign"),
            ];
            all.into_iter().filter(|(is, _)| *is).map(|(_, name)| name).collect::<Vec<_>>().join(" ")
        };
        looks(text).into_iter().map(|piece| (&text[piece.range], name(piece.look))).collect()
    }

    #[test]
    fn formatting_is_found_with_its_signs() {
        let expected = [("**", "bold sign"), ("no", "bold"), ("**", "bold sign")];
        assert_eq!(seen("Oh **no** that"), expected.map(|(text, look)| (text, look.to_owned())));
        let expected = [
            ("**", "bold sign"),
            ("a ", "bold"),
            ("_", "bold italic sign"),
            ("b", "bold italic"),
            ("_", "bold italic sign"),
            ("**", "bold sign"),
        ];
        assert_eq!(seen("**a _b_**"), expected.map(|(text, look)| (text, look.to_owned())));
        let expected = [("[", "link sign"), ("ø", "link"), ("](https://a.example)", "link sign")];
        assert_eq!(seen("ææ\n[ø](https://a.example)"), expected.map(|(text, look)| (text, look.to_owned())));
    }

    #[test]
    fn it_is_found_where_it_was_written() {
        // Lines, backslashes and what ends a list are added for Markdown, and none of it moves anything.
        let text = "C:\\x\n24. desember\n- a\n- **b**\nx _y_\n> q\nz **ø**";
        let bold: Vec<_> = seen(text).into_iter().filter(|(_, look)| look == "bold").collect();
        assert_eq!(bold, [("b", "bold".into()), ("ø", "bold".into())]);
        let signs: Vec<_> = seen(text).into_iter().filter(|(_, look)| look.contains("sign")).collect();
        let signs: Vec<_> = signs.iter().map(|(text, _)| *text).collect();
        assert_eq!(signs, ["- ", "- ", "**", "**", "_", "_", "> ", "**", "**"]);
        assert!(seen("Only words, 2 * 3 and a_b_c.").is_empty());
    }

    #[test]
    fn a_link_is_known_by_any_place_in_it() {
        let text = "See\n[this **one**](https://a.example) or https://b.example";
        let link = link_at(text, 8).unwrap();
        assert_eq!(&text[link.range], "[this **one**](https://a.example)");
        assert_eq!((link.words.as_str(), link.address.as_str()), ("this one", "https://a.example"));
        assert_eq!(link_at(text, text.len()).unwrap().address, "https://b.example");
        assert_eq!(link_at(text, 1), None);
    }
}
