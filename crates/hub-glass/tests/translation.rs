//! There is one shader for every system, and `src/glass.hlsl` is only a translation of it.

mod translated;

#[test]
fn the_shader_for_windows_is_up_to_date() {
    let is_same = include_str!("../src/glass.hlsl").replace("\r\n", "\n") == translated::hlsl();
    assert!(is_same, "glass.wgsl was changed: run `cargo run -p hub-glass --example translate`");
}
