//! What is different between two versions of a file.

use std::ops::Range;

use hub_client::protocol::ai::computer::{ChangeKind, FileChange};
use imara_diff::{Algorithm, BasicLineDiffPrinter, Diff, InternedInput, UnifiedDiffConfig};

/// Nobody reads a longer one, and it is kept with the conversation.
const LONGEST: usize = 24_000;
/// Comparing larger files takes too long for what it is worth.
const LARGEST: usize = 2 * 1024 * 1024;

fn compare<'a>(old: &'a str, new: &'a str) -> (InternedInput<&'a str>, Diff) {
    let input = InternedInput::new(old, new);
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);
    (input, diff)
}

/// Lines that went away, counted from 0, and how many came instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    pub gone: Range<usize>,
    pub new: usize,
}

/// Where lines of an old text are in the new one, unless one of them was touched or something came between them.
/// Counted from 0.
pub fn moved(old: &str, new: &str, lines: Range<usize>) -> Option<Range<usize>> {
    let (_, diff) = compare(old, new);
    let hunks = diff
        .hunks()
        .map(|hunk| Hunk { gone: hunk.before.start as usize..hunk.before.end as usize, new: hunk.after.len() });
    moved_by(hunks, lines)
}

/// The same when it is known what has changed. The hunks are in the order of the old text.
pub fn moved_by(hunks: impl IntoIterator<Item = Hunk>, lines: Range<usize>) -> Option<Range<usize>> {
    let mut shift = 0_i64;
    for Hunk { gone, new } in hunks {
        if gone.start >= lines.end {
            break;
        }
        let touches = if gone.is_empty() { gone.start > lines.start } else { gone.end > lines.start };
        if touches {
            return None;
        }
        shift += new as i64 - gone.len() as i64;
    }
    let start = usize::try_from(lines.start as i64 + shift).ok()?;
    Some(start..start + lines.len())
}

/// What is different in a text, for those who know the old one.
pub fn differences(old: &str, new: &str) -> String {
    let (input, diff) = compare(old, new);
    let mut config = UnifiedDiffConfig::default();
    config.context_len(1);
    diff.unified_diff(&BasicLineDiffPrinter(&input.interner), config, &input).to_string()
}

/// What to show of a change. `None` stands for a file that is not there.
pub fn change(path: String, old: Option<&[u8]>, new: Option<&[u8]>) -> FileChange {
    let kind = match (old, new) {
        (None, _) => ChangeKind::Created,
        (_, None) => ChangeKind::Deleted,
        _ => ChangeKind::Changed,
    };
    let text = |bytes: Option<&[u8]>| match bytes {
        None => Some(String::new()),
        Some(bytes) if bytes.len() > LARGEST || bytes.iter().take(8000).any(|byte| *byte == 0) => None,
        Some(bytes) => Some(String::from_utf8_lossy(bytes).replace("\r\n", "\n")),
    };
    let (Some(old), Some(new)) = (text(old), text(new)) else {
        return FileChange { path, kind, added: 0, removed: 0, diff: String::new() };
    };
    let (input, diff) = compare(&old, &new);
    let (added, removed) = (diff.count_additions() as usize, diff.count_removals() as usize);
    let text =
        diff.unified_diff(&BasicLineDiffPrinter(&input.interner), UnifiedDiffConfig::default(), &input).to_string();
    let text = if text.len() > LONGEST { String::new() } else { text };
    FileChange { path, kind, added, removed, diff: text }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_found_again() {
        let old = "a\nb\nc\nd\ne\n";
        assert_eq!(moved(old, "new\na\nb\nc\nd\ne\n", 2..4), Some(3..5));
        assert_eq!(moved(old, "a\nb\nX\nd\ne\n", 2..4), None);
        assert_eq!(moved(old, "a\nb\nc\nnew\nd\ne\n", 2..4), None);
        assert_eq!(moved(old, "a\nb\nc\nd\nnew\n", 2..4), Some(2..4));
        assert_eq!(moved(old, "b\nc\nd\ne\n", 2..4), Some(1..3));
    }

    #[test]
    fn changes_can_be_shown() {
        let shown = change("a".into(), Some(b"one\r\ntwo\r\n"), Some(b"one\r\n2\r\n3\r\n"));
        assert_eq!((shown.kind, shown.added, shown.removed), (ChangeKind::Changed, 2, 1));
        assert!(shown.diff.contains("-two\n+2\n+3\n"), "{}", shown.diff);
        assert_eq!(change("a".into(), None, Some(b"\0")).diff, "");
        assert_eq!(change("a".into(), Some(b"x\n"), None).kind, ChangeKind::Deleted);
    }
}
