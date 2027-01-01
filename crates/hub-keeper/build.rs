use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io,
    path::{Path, PathBuf},
};

fn main() -> io::Result<()> {
    // Two versions of the hub often have the same keeper, and then the new one doesn't have to take over.
    let mut files = Vec::new();
    find(Path::new("src"), &mut files)?;
    files.sort();
    let mut all = DefaultHasher::new();
    for file in files {
        fs::read_to_string(file)?.lines().for_each(|line| line.hash(&mut all));
    }
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rustc-env=KEEPER_CODE={:016x}", all.finish());
    hub_stamp::stamp("homehub-background", "Private Home Hub, in the background", "../hub-desktop/windows/app.ico");
    Ok(())
}

fn find(folder: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.is_dir() { find(&path, files)? } else { files.push(path) }
    }
    Ok(())
}
