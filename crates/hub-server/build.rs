use std::{
    collections::BTreeMap,
    env, fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

fn main() {
    hub_stamp::stamp("homehub-server", "Private Home Hub, server", "../hub-desktop/windows/app.ico");

    // Every feature changes its tables with files in a folder called `migrations`. A new one is a new dependency.
    println!("cargo:rerun-if-changed=Cargo.toml");
    let crates = Path::new(&env::var_os("CARGO_MANIFEST_DIR").expect("cargo says where the crate is")).join("..");
    let mut files = BTreeMap::new();
    for feature in fs::read_dir(crates).expect("the crates are there").flatten() {
        let migrations = feature.path().join("migrations");
        if migrations.is_dir() {
            println!("cargo:rerun-if-changed={}", migrations.display());
            read(&migrations, Path::new(&feature.file_name()), &mut files);
        }
    }
    let mut hasher = DefaultHasher::new();
    files.hash(&mut hasher);
    println!("cargo:rustc-env=HUB_SHAPE_OF_DATA={:016x}", hasher.finish());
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
