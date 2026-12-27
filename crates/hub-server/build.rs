use std::{
    collections::BTreeMap,
    env, fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

fn main() {
    hub_stamp::stamp("homehub-server", "Private Home Hub, server", "../hub-desktop/windows/app.ico");

    // Every feature changes its tables with files in a folder called `migrations`, and some have a second one for another
    // database. A new one is a new dependency.
    println!("cargo:rerun-if-changed=Cargo.toml");
    let crates = Path::new(&env::var_os("CARGO_MANIFEST_DIR").expect("cargo says where the crate is")).join("..");
    let mut files = BTreeMap::new();
    for feature in fs::read_dir(crates).expect("the crates are there").flatten() {
        for folder in fs::read_dir(feature.path()).into_iter().flatten().flatten().filter(|folder| has_migrations(folder)) {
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
    let mut hasher = DefaultHasher::new();
    files.hash(&mut hasher);
    println!("cargo:rustc-env=HUB_SHAPE_OF_DATA={:016x}", hasher.finish());
}

/// Migrations are files such as `0001_pets.sql`, or folders with them.
fn has_migrations(folder: &fs::DirEntry) -> bool {
    let is_migration = |file: fs::DirEntry| {
        let name = file.file_name();
        name.to_str().is_some_and(|name| name.ends_with(".sql") && name.starts_with(|first: char| first.is_ascii_digit()))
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
