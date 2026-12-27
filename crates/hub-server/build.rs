use std::{
    collections::BTreeMap,
    env, fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};

/// The migrations of the last public version, as `scripts/keep-migrations.sh` writes them down.
const RELEASED: &str = "released-migrations.txt";

fn main() {
    hub_stamp::stamp("homehub-server", "Private Home Hub, server", "../hub-desktop/windows/app.ico");

    // Every feature changes its tables with files in a folder called `migrations`, and some have a second one for another
    // database. A new one is a new dependency.
    println!("cargo:rerun-if-changed=Cargo.toml");
    let crates = Path::new(&env::var_os("CARGO_MANIFEST_DIR").expect("cargo says where the crate is")).join("..");
    let mut files = BTreeMap::new();
    for feature in fs::read_dir(crates).expect("the crates are there").flatten() {
        for folder in fs::read_dir(feature.path()).into_iter().flatten().flatten().filter(has_migrations) {
            println!("cargo:rerun-if-changed={}", folder.path().display());
            read(&folder.path(), &Path::new(&feature.file_name()).join(folder.file_name()), &mut files);
        }
    }
    let mut numbers = BTreeMap::new();
    for file in files.keys() {
        // The hub would refuse the second one when it starts. It happens when two people add one at the same time.
        if let Some(other) = numbers.insert((file.parent(), number(file)), file) {
            panic!(
                "{} and {} have the same number. Give the newer one the next number, or see docs/your-own-version.md \
                 if one of them belongs to a fork",
                other.display(),
                file.display()
            );
        }
    }
    println!("cargo:rerun-if-changed={RELEASED}");
    if let Some(changed) = changed(&fs::read_to_string(RELEASED).expect("the list is there"), &files) {
        panic!(
            "{changed} was changed, renamed or removed, but homes that people have already ran it, and would refuse to \
             start. Bring it back as it was, and add a new migration for the change",
        );
    }
    let mut hasher = DefaultHasher::new();
    files.hash(&mut hasher);
    println!("cargo:rustc-env=HUB_SHAPE_OF_DATA={:016x}", hasher.finish());
    pack_the_source_code();
}

/// The assistant looks up in there how something works. While somebody develops, it reads the files themselves, so that not
/// every change of any of them builds the hub again. With `HOMEHUB_PACK_SOURCE`, a program that is built for another computer
/// has it too.
fn pack_the_source_code() {
    let var = |name: &str| env::var(name).unwrap_or_else(|_| panic!("cargo sets {name}"));
    let folder = PathBuf::from(var("CARGO_MANIFEST_DIR"));
    let root = folder.ancestors().nth(2).expect("this is one of the crates of the hub");
    let mut packed = Vec::new();
    println!("cargo:rerun-if-env-changed=HOMEHUB_PACK_SOURCE");
    if var("PROFILE") == "release" || env::var_os("HOMEHUB_PACK_SOURCE").is_some() {
        for place in hub_source_code::places(root).expect("the folder is there") {
            println!("cargo:rerun-if-changed={}", place.display());
        }
        // The smallest takes up to a minute, which is only worth it for what many people download.
        let level = if env::var_os("HOMEHUB_VERSION").is_some() { 19 } else { 9 };
        packed = hub_source_code::pack(root, level).expect("the source code is there");
    }
    fs::write(Path::new(&var("OUT_DIR")).join("source-code.zst"), packed)
        .expect("the folder to build in can be written");
}

/// The first of the released migrations that isn't there any more as it was.
fn changed<'a>(released: &'a str, files: &BTreeMap<PathBuf, Vec<u8>>) -> Option<&'a str> {
    released.lines().filter_map(|line| line.split_once("  ")).find_map(|(print, name)| {
        let file = files.get(Path::new(name.strip_prefix("crates/")?));
        let is_same = file.is_some_and(|sql| {
            Sha256::digest(sql).iter().map(|byte| format!("{byte:02x}")).collect::<String>() == print
        });
        (!is_same).then_some(name)
    })
}

/// Migrations are files such as `0001_pets.sql`, or folders with them.
fn has_migrations(folder: &fs::DirEntry) -> bool {
    let is_migration = |file: fs::DirEntry| {
        let name = file.file_name();
        name.to_str()
            .is_some_and(|name| name.ends_with(".sql") && name.starts_with(|first: char| first.is_ascii_digit()))
    };
    folder.file_name() == "migrations" || fs::read_dir(folder.path()).into_iter().flatten().flatten().any(is_migration)
}

/// The number that a migration begins with, and all of its name if there is none.
fn number(file: &Path) -> &str {
    let name = file.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    name.split('_').next().unwrap_or(name)
}

/// Reads all files in a folder and in those inside of it, under names that are the same on every computer.
fn read(folder: &Path, name: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
    for entry in fs::read_dir(folder).expect("the folder is there").flatten() {
        let (path, name) = (entry.path(), name.join(entry.file_name()));
        if path.is_dir() {
            read(&path, &name, files);
        } else {
            files.insert(name, fs::read(path).expect("it can be read"));
        }
    }
}
