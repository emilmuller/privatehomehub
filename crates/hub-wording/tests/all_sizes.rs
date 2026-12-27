//! Finds text with a size of its own, and faces that are too small. If this fails, `docs/reading.md` says why and what to
//! use instead.

use std::{fmt::Write, fs, path::Path};

use regex::Regex;

/// The type ramp itself.
const RAMP: &str = "hub-ui/src/style.rs";
/// The buttons of the window are signs from a font of the system, and that says how large they are.
const WINDOW: &str = "hub-ui/src/window.rs";
/// Nothing is smaller than this.
const SMALLEST: f32 = 12.;
/// In a smaller face, nobody recognizes who it is. `hub_ui::LEAST_FACE` is the same.
const SMALLEST_FACE: f32 = 28.;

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

#[test]
fn faces_are_large_enough_to_recognize() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("the folder of all crates");
    let size = Regex::new(r"^\.size\(p[xt]\((\d+(?:\.\d*)?)\)\)").expect("a pattern");
    let mut report = String::new();
    for file in sources::sources(crates).into_iter().filter(|file| file.extension().is_some_and(|kind| kind == "rs")) {
        let source = fs::read_to_string(&file).expect("a readable source file");
        for (at, start) in source.match_indices("Avatar::new") {
            let calls = calls(&source[at + start.len()..]);
            let sizes = calls.iter().filter_map(|call| size.captures(call)?[1].parse::<f32>().ok());
            if sizes.last().is_some_and(|size| size < SMALLEST_FACE) {
                let name = file.strip_prefix(crates).unwrap_or(&file).display().to_string();
                let _ = writeln!(report, "crates/{name}:{}", source[..at].matches('\n').count() + 1);
            }
        }
    }
    assert!(report.is_empty(), "Draw these faces with `LEAST_FACE`, or show fewer of them:\n\n{report}");
}

/// What is called on something, one after the other: `.of(id)` and `.size(px(28.))` for `(name).of(id).size(px(28.))`.
fn calls(mut rest: &str) -> Vec<&str> {
    let mut calls = Vec::new();
    loop {
        let mut open = 0;
        let end = rest.char_indices().find_map(|(at, letter)| {
            open += i32::from(letter == '(') - i32::from(letter == ')');
            (open == 0 && letter == ')').then_some(at + 1)
        });
        let Some(end) = end else { return calls };
        calls.push(&rest[..end]);
        rest = rest[end..].trim_start();
        if !rest.starts_with('.') {
            return calls;
        }
    }
}

#[path = "sources/mod.rs"]
mod sources;
