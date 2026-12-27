//! Remembers who publishes this version, and which system it is built for, because a program cannot ask for that later.

mod publisher;

use std::path::Path;

use publisher::publisher;

fn main() {
    println!("cargo:rerun-if-env-changed=HOMEHUB_VERSION");
    println!("cargo:rerun-if-env-changed=HOMEHUB_RELEASE_KEY");
    println!("cargo:rerun-if-env-changed=HOMEHUB_RELEASES");
    println!("cargo:rustc-env=HUB_TARGET={}", std::env::var("TARGET").expect("cargo says what it builds for"));
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).expect("this is one of the crates of the hub");
    println!("cargo:rustc-env=HUB_REPOSITORY={}", publisher(root, "repository"));
    println!("cargo:rustc-env=HUB_RELEASE_KEY={}", publisher(root, "key"));
}
