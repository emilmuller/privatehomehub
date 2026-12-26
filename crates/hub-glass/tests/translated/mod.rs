use std::borrow::Cow;

use naga::{
    back::hlsl,
    front::wgsl,
    valid::{Capabilities, ValidationFlags, Validator},
};

/// The shader in the language of Direct3D 11. gpui uses the first places for buffers, textures and samplers, so the glass
/// stays away from them and leaves everything as it was.
pub fn hlsl() -> String {
    let source = include_str!("../../src/glass.wgsl");
    let module = wgsl::parse_str(source).unwrap_or_else(|error| panic!("{}", error.emit_to_string(source)));
    let info = Validator::new(ValidationFlags::all(), Capabilities::empty())
        .validate(&module)
        .unwrap_or_else(|error| panic!("{}", error.emit_to_string(source)));
    let bindings = [(0, 0, 4), (0, 1, 8), (0, 2, 9), (1, 0, 5), (1, 1, 10)];
    let binding_map = bindings.into_iter().map(|(group, binding, register)| {
        let at = naga::ResourceBinding { group, binding };
        (at, hlsl::BindTarget { register, ..Default::default() })
    });
    let options = hlsl::Options {
        shader_model: hlsl::ShaderModel::V5_0,
        binding_map: binding_map.collect(),
        restrict_indexing: false,
        force_loop_bounding: false,
        ..Default::default()
    };
    let mut written = String::new();
    let pipeline = hlsl::PipelineOptions::default();
    hlsl::Writer::new(&mut written, &options, &pipeline)
        .write(&module, &info, None)
        .expect("Direct3D knows everything that the shader needs");
    let lines: Vec<_> = written.lines().filter_map(for_direct3d_11).collect();
    format!("// Made from glass.wgsl by `cargo run -p hub-glass --example translate`.\n\n{}\n", lines.join("\n"))
}

/// naga hands samplers over in one list for everything, which Direct3D 11 doesn't have. We only have one sampler.
fn for_direct3d_11(line: &str) -> Option<Cow<'_, str>> {
    if let Some((name, _)) = line.strip_prefix("static const SamplerState ").and_then(|rest| rest.split_once(" = ")) {
        return Some(format!("SamplerState {name} : register(s4);").into());
    }
    let is_list = line.contains("SamplerHeap[2048]") || line.contains("SamplerIndexArray :");
    (!is_list).then_some(line.into())
}
