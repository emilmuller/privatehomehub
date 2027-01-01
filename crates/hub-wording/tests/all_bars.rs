//! Finds boxes that scroll without a scrollbar, where nobody sees that there is more.

use std::{fmt::Write, fs, path::Path};

/// Where `.scrolls()` comes from.
const SCROLLS: &str = "hub-ui/src/scroll.rs";

#[test]
fn everything_that_scrolls_has_a_scrollbar() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("the folder of all crates");
    let mut report = String::new();
    for file in sources::sources(crates) {
        let name = file.strip_prefix(crates).unwrap_or(&file).to_string_lossy().replace('\\', "/");
        if !name.ends_with(".rs") || name == SCROLLS {
            continue;
        }
        let source = fs::read_to_string(&file).expect("a readable source file");
        for (line, text) in source.lines().enumerate() {
            if text.contains(".overflow_y_scroll()") || text.contains(".overflow_scroll()") {
                let _ = writeln!(report, "crates/{name}:{}\n    {}", line + 1, text.trim());
            }
        }
    }
    assert!(report.is_empty(), "Use `.scrolls()` or `.scrolls_both_ways()` instead:\n\n{report}");
}

mod sources;
