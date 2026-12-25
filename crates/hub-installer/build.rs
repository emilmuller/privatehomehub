use std::{env, fs, path::Path};

/// The package of the app that goes into the installer, as `homehub-release pack` has made it. The path is absolute.
const PACKAGE: &str = "HOMEHUB_APP_PACKAGE";

fn main() {
    hub_stamp::stamp("homehub-setup", "Private Home Hub Setup", "../hub-desktop/windows/app.ico");
    println!("cargo:rerun-if-env-changed={PACKAGE}");
    let into = Path::new(&env::var_os("OUT_DIR").expect("cargo says where to build")).join("app.tar.zst");
    match env::var_os(PACKAGE).filter(|package| !package.is_empty()) {
        Some(package) => {
            println!("cargo:rerun-if-changed={}", Path::new(&package).display());
            fs::copy(package, into).expect("the package of the app is there");
        }
        // Somebody only wants to know whether all of it builds.
        None => fs::write(into, []).expect("the folder to build in can be written"),
    }
}
