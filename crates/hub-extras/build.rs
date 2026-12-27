//! Puts all extras into the program, or only the fingerprints of their packages if there are packages.

use std::{
    env,
    fmt::Write,
    fs,
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};

/// The folder with the packages that `homehub-release extras` has made. The path is absolute.
const PACKAGES: &str = "HOMEHUB_EXTRAS";

fn main() {
    println!("cargo:rerun-if-env-changed={PACKAGES}");
    println!("cargo:rerun-if-changed=files");
    let packages = env::var_os(PACKAGES).filter(|folder| !folder.is_empty()).map(PathBuf::from);
    let here = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("cargo says where this is"));
    // A page has none of them yet.
    let is_page = env::var("CARGO_CFG_TARGET_FAMILY").is_ok_and(|family| family == "wasm");
    let extras = if is_page { vec![] } else { sorted(&here.join("files")) };

    let is_apart = packages.is_some() || is_page;
    let mut list = format!("pub const APART: bool = {is_apart};\nstatic ALL: &[(&str, Place)] = &[\n");
    for extra in &extras {
        let name = name(extra);
        let place = match &packages {
            Some(packages) => apart(packages, &format!("extra-{name}.tar.zst")),
            None => built_in(extra),
        };
        writeln!(list, "    ({name:?}, {place}),").expect("text can always grow");
    }
    if let Some(packages) = &packages {
        let target = env::var("TARGET").expect("cargo says what it builds for");
        let place = apart(packages, &format!("extra-diagrams-{target}.tar.zst"));
        writeln!(list, "    (\"diagrams\", {place}),").expect("text can always grow");
    }
    list.push_str("];\n");
    let into = Path::new(&env::var_os("OUT_DIR").expect("cargo says where to build")).join("list.rs");
    fs::write(into, list).expect("the folder to build in can be written");
}

fn sorted(folder: &Path) -> Vec<PathBuf> {
    let files = fs::read_dir(folder).unwrap_or_else(|error| panic!("{}: {error}", folder.display()));
    let mut files: Vec<PathBuf> = files.map(|file| file.expect("a folder can be read").path()).collect();
    files.sort();
    files
}

fn name(path: &Path) -> &str {
    path.file_name().and_then(|name| name.to_str()).expect("we name our files ourselves")
}

fn built_in(extra: &Path) -> String {
    let files: Vec<String> =
        sorted(extra).iter().map(|file| format!("({:?}, include_bytes!({file:?}))", name(file))).collect();
    format!("Place::BuiltIn(&[{}])", files.join(", "))
}

fn apart(packages: &Path, file: &str) -> String {
    let package = packages.join(file);
    println!("cargo:rerun-if-changed={}", package.display());
    let bytes = fs::read(&package).unwrap_or_else(|error| panic!("{}: {error}", package.display()));
    let fingerprint = Sha256::digest(&bytes).iter().fold(String::new(), |all, byte| format!("{all}{byte:02x}"));
    format!("Place::Apart {{ file: {file:?}, size: {}, fingerprint: {fingerprint:?} }}", bytes.len())
}
