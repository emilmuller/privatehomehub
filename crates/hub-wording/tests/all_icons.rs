//! Finds icons that nobody has drawn. The app would leave their place empty.

use std::{fmt::Write, fs, path::Path};

use regex::Regex;

#[test]
fn every_icon_is_there() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("the folder of all crates");
    let icon = Regex::new(r#"\bIcon::Named\("([^"]+)"\)"#).expect("a pattern");
    let mut report = String::new();
    for file in sources::sources(crates).into_iter().filter(|file| file.extension().is_some_and(|kind| kind == "rs")) {
        let source = fs::read_to_string(&file).expect("a readable source file");
        for found in icon.captures_iter(&source).filter(|found| hub_icons::find(&found[1]).is_none()) {
            let name = file.strip_prefix(crates).unwrap_or(&file).display().to_string();
            let line = source[..found.get(0).expect("all of it").start()].matches('\n').count() + 1;
            let _ = writeln!(report, "crates/{name}:{line}\n    {}", &found[1]);
        }
    }
    assert!(report.is_empty(), "Use one from crates/hub-icons/src/drawings.txt, or draw it there:\n\n{report}");
}

#[path = "sources/mod.rs"]
mod sources;
