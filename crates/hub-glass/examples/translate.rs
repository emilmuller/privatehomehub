//! Makes `glass.hlsl` for Direct3D from `glass.wgsl`, so that there is only one shader. A test says when that has to be
//! done again.
//!
//! ```sh
//! cargo run -p hub-glass --example translate
//! ```

#[path = "../tests/translated/mod.rs"]
mod translated;

fn main() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/glass.hlsl");
    std::fs::write(path, translated::hlsl()).expect("the file can be written");
}
