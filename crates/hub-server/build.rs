//! Puts the icon and version in the Windows programs. Does nothing for other systems.

fn main() {
    println!("cargo:rerun-if-changed=windows");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        embed_resource::compile("windows/server.rc", embed_resource::NONE)
            .manifest_optional()
            .expect("the icon is valid");
    }
}
