//! Finds text with a size of its own. If this fails, `docs/reading.md` says why and what to use instead.

use std::{fmt::Write, fs, path::Path};

use regex::Regex;

/// The type ramp itself.
const RAMP: &str = "hub-ui/src/style.rs";
/// The buttons of the window are signs from a font of the system, and that says how large they are.
const WINDOW: &str = "hub-ui/src/window.rs";
/// Nothing is smaller than this.
const SMALLEST: f32 = 12.;

#[test]
fn all_text_has_a_size_of_the_type_ramp() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("the folder of all crates");
    let own = Regex::new(r"\.(text_size|line_height)\([^)]").expect("a pattern");
    let small = Regex::new(r"\.(?:heading|text_as_large_as)\([^\n]*?\bp[tx]\((\d+(?:\.\d*)?)\)").expect("a pattern");
    let mut report = String::new();
    for file in sources::sources(crates) {
        let name = file.strip_prefix(crates).unwrap_or(&file).to_string_lossy().replace('\\', "/");
        if !name.ends_with(".rs") || [RAMP, WINDOW].contains(&name.as_str()) {
            continue;
        }
        let source = fs::read_to_string(&file).expect("a readable source file");
        for (line, text) in source.lines().enumerate() {
            let size = small.captures(text).and_then(|found| found[1].parse::<f32>().ok());
            if own.is_match(text) || size.is_some_and(|size| size < SMALLEST) {
                let _ = writeln!(report, "crates/{name}:{}\n    {}", line + 1, text.trim());
            }
        }
    }
    assert!(report.is_empty(), "Use a name from the type ramp, such as `text_body` or `letters`:\n\n{report}");
}

#[path = "sources/mod.rs"]
mod sources;
