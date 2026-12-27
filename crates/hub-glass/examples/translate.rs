//! Makes the shaders for Direct3D from those in WGSL, so that there is only one of each. A test says when that has to be
//! done again.
//!
//! ```sh
//! cargo run -p hub-glass --example translate
//! ```

#[path = "../tests/translated/mod.rs"]
mod translated;

fn main() {
    for shader in translated::SHADERS {
        std::fs::write(shader.hlsl_path(), translated::hlsl(&shader)).expect("the file can be written");
    }
}
