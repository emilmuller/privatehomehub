//! There is one of each shader for every system, and the files for Direct3D are only a translation.

mod translated;

#[test]
fn the_shaders_for_windows_are_up_to_date() {
    for shader in translated::SHADERS {
        let is_same = std::fs::read_to_string(shader.hlsl_path())
            .is_ok_and(|written| written.replace("\r\n", "\n") == translated::hlsl(&shader));
        assert!(is_same, "{}.wgsl was changed: run `cargo run -p hub-glass --example translate`", shader.path);
    }
}
