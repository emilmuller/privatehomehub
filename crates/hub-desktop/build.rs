fn main() {
    hub_stamp::stamp("homehub", "Private Home Hub", "windows/app.ico");
    if std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|env| env == "msvc") {
        // As much room for the main thread as on other systems. Windows gives a program 1 MB unless it asks for more,
        // and a development build can need that while it starts.
        println!("cargo:rustc-link-arg-bins=/STACK:{}", 8 << 20);
        // Windows N comes without these. The app has to start there as well, only without video.
        for library in ["mf", "mfplat", "mfreadwrite"] {
            println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{library}.dll");
        }
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }
}
