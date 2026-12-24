//! Remembers which system this is built for, because a program cannot ask for that later.

fn main() {
    println!("cargo:rerun-if-env-changed=HOMEHUB_VERSION");
    println!("cargo:rerun-if-env-changed=HOMEHUB_RELEASE_KEY");
    println!("cargo:rerun-if-env-changed=HOMEHUB_RELEASES");
    println!("cargo:rustc-env=HUB_TARGET={}", std::env::var("TARGET").expect("cargo says what it builds for"));
}
