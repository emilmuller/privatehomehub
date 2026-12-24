fn main() {
    hub_stamp::stamp("homehub", "Private Home Hub", "windows/app.ico");
    // As much room for the main thread as on other systems. Windows gives a program 1 MB unless it asks for more, and
    // a development build can need that while it starts.
    if std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|env| env == "msvc") {
        println!("cargo:rustc-link-arg-bins=/STACK:{}", 8 << 20);
    }
}
