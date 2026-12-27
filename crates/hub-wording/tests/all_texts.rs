//! Reads the texts of all crates. If this fails, `docs/wording.md` says why and what to write.

use std::{fmt::Write, fs, path::Path};

use hub_wording::{Language, Place, slips};

/// They name what must not be written, or belong to what a family of our tests says.
const EXCEPT: [&str; 5] =
    ["hub-wording/", "hub-test-home/", "hub-eval/", "hub-agent/src/writing.rs", "hub-mail/src/write.rs"];

/// Texts that are right as they are, although a rule finds something in them.
const RIGHT: [&str; 2] = ["Does not repeat", "Do not disturb"];

#[test]
fn nothing_sounds_like_an_ai() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("the folder of all crates");
    let mut report = String::new();
    for file in sources::sources(crates) {
        let name = file.strip_prefix(crates).unwrap_or(&file).to_string_lossy().replace('\\', "/");
        if EXCEPT.iter().any(|except| name.starts_with(except)) {
            continue;
        }
        let owner = name.split('/').next().unwrap_or_default();
        let language = if name.ends_with(".js") { Language::Script } else { Language::Rust };
        let is_app = owner.ends_with("-ui")
            || ["hub-ui", "hub-app", "hub-desktop", "hub-setup"].contains(&owner)
            || language == Language::Script && ["hub-screens", "hub-plugins"].contains(&owner);
        let source = fs::read_to_string(&file).expect("a readable source file");
        for slip in slips(&source, language, if is_app { Place::App } else { Place::Hub }) {
            if !RIGHT.iter().any(|right| slip.found.contains(right)) {
                let _ =
                    writeln!(report, "crates/{name}:{}\n    “{}”\n    Write {}.", slip.line, slip.found, slip.instead);
            }
        }
    }
    assert!(report.is_empty(), "docs/wording.md says how to word these:\n\n{report}");
}

#[path = "sources/mod.rs"]
mod sources;
