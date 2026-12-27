//! Reads `publisher.toml` while something is built. `hub-licenses` uses it as well.

use std::{fs, path::Path};

/// The value behind a name, such as `repository`. Every line has one of them, so this needs no library.
pub fn publisher(root: &Path, name: &str) -> String {
    let file = root.join("publisher.toml");
    println!("cargo:rerun-if-changed={}", file.display());
    let text = fs::read_to_string(&file).unwrap_or_else(|error| panic!("couldn't read {}: {error}", file.display()));
    let value = text.lines().find_map(|line| line.strip_prefix(name)?.trim_start().strip_prefix('='));
    let value = value.and_then(|value| value.trim().strip_prefix('"')?.strip_suffix('"'));
    value.unwrap_or_else(|| panic!("{} doesn't say what the {name} is", file.display())).to_owned()
}
