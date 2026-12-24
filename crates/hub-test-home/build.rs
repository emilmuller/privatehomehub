//! Gives the Windows program a stack as large as on other systems.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // As much room for the main thread as on other systems. Windows gives a program 1 MB unless it asks for more, and
    // a development build can need that while it starts.
    if std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|env| env == "msvc") {
        println!("cargo:rustc-link-arg-bins=/STACK:{}", 8 * 1024 * 1024);
    }
}
