//! Finds what lies on a photo, in the dark or on the accent color and may still have the colors of the app, where dark
//! words are lost by day. If this fails, `docs/reading.md` says why and what to do instead.

use std::{fmt::Write, fs, path::Path};

use regex::Regex;

/// Where something is made that lies above all else.
const IN_FRONT: &str = "hub-ui/src/in_front.rs";

#[test]
fn what_has_a_ground_of_its_own_has_colors_of_its_own() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("the folder of all crates");
    let draws = Regex::new(
        r"[^\w.](over_photo|by_night|main_row|in_message|in_danger|on_glass|over_window)\([^;{}]*?\|(\w+, )?\w+\| ",
    )
    .expect("a pattern");
    let late = Regex::new(r"(?:^|[^\w.])deferred\(").expect("a pattern");
    let mut report = String::new();
    for file in sources::sources(crates) {
        let name = file.strip_prefix(crates).unwrap_or(&file).to_string_lossy().replace('\\', "/");
        if !name.ends_with(".rs") {
            continue;
        }
        let source = fs::read_to_string(&file).expect("a readable source file");
        let line_of = |at: usize| source[..at].matches('\n').count() + 1;
        for found in draws.captures_iter(&source) {
            let (whole, helper) = (found.get(0).expect("all of it"), &found[1]);
            let inside = until_closed(&source[whole.end()..]);
            for outside in ["style", "c", "colors"].into_iter().filter(|name| comes_from_outside(inside, name)) {
                let _ = writeln!(report, "crates/{name}:{}\n    `{outside}` in `{helper}`", line_of(whole.start()));
            }
        }
        if name != IN_FRONT {
            for found in late.find_iter(&source) {
                let _ = writeln!(report, "crates/{name}:{}\n    `deferred`", line_of(found.end()));
            }
        }
    }
    assert!(
        report.is_empty(),
        "Ask for the style inside of what is drawn, and use `foremost` instead of `deferred`:\n\n{report}"
    );
}

/// Everything up to the bracket that closes what is already open.
fn until_closed(source: &str) -> &str {
    let mut open = 0;
    let end = source.char_indices().find(|(_, letter)| {
        match letter {
            '(' | '[' | '{' => open += 1,
            ')' | ']' | '}' => open -= 1,
            _ => {}
        }
        open < 0
    });
    end.map_or(source, |(end, _)| &source[..end])
}

/// Whether something with this name is used before it is made there.
fn comes_from_outside(inside: &str, name: &str) -> bool {
    let used = Regex::new(&format!(r"(?:^|[^\w.]){name}\b[.,)]")).expect("a pattern");
    let made = Regex::new(&format!(r"\blet {name} =|[|,(] *{name}[,|:]")).expect("a pattern");
    match (used.find(inside), made.find(inside)) {
        (Some(used), Some(made)) => used.start() < made.start(),
        (used, _) => used.is_some(),
    }
}

#[test]
fn it_finds_a_style_from_outside() {
    let call = |inside: &str| comes_from_outside(until_closed(inside), "style");
    assert!(call("div().text_color(style.colors.text)) style"));
    assert!(call("{ div().text_body(&style) })"));
    assert!(!call("{ let style = cx.style(); div().text_body(&style) })"));
    assert!(!call("self.view(window, cx)); div().text_body(&style)"));
}

#[path = "sources/mod.rs"]
mod sources;
