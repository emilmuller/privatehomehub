use std::borrow::Cow;

use naga::{
    back::hlsl,
    front::wgsl,
    valid::{Capabilities, ValidationFlags, Validator},
};

/// One of our shaders.
pub struct Shader {
    /// Where it is, without the ending that says in which language.
    pub path: &'static str,
    wgsl: &'static str,
    /// The group and the number of each thing that it needs, and its place in Direct3D 11. gpui uses the first places for
    /// buffers, textures and samplers, so we stay away from them and leave everything as it was.
    places: &'static [(u32, u32, u32)],
}

pub const SHADERS: [Shader; 2] = [
    Shader {
        path: "src/glass",
        wgsl: include_str!("../../src/glass.wgsl"),
        places: &[(0, 0, 4), (0, 1, 8), (0, 2, 9), (1, 0, 5), (1, 1, 10)],
    },
    Shader { path: "src/spark/spark", wgsl: include_str!("../../src/spark/spark.wgsl"), places: &[(0, 0, 4)] },
];

impl Shader {
    /// Where its translation is.
    pub fn hlsl_path(&self) -> String {
        format!("{}/{}.hlsl", env!("CARGO_MANIFEST_DIR"), self.path)
    }
}

/// The shader in the language of Direct3D 11.
pub fn hlsl(shader: &Shader) -> String {
    let source = shader.wgsl;
    let module = wgsl::parse_str(source).unwrap_or_else(|error| panic!("{}", error.emit_to_string(source)));
    let info = Validator::new(ValidationFlags::all(), Capabilities::empty())
        .validate(&module)
        .unwrap_or_else(|error| panic!("{}", error.emit_to_string(source)));
    let binding_map = shader.places.iter().map(|&(group, binding, register)| {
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
    let name = shader.path.rsplit('/').next().unwrap_or_default();
    format!("// Made from {name}.wgsl by `cargo run -p hub-glass --example translate`.\n\n{}\n", lines.join("\n"))
}

/// naga hands samplers over in one list for everything, which Direct3D 11 doesn't have. We only have one sampler.
fn for_direct3d_11(line: &str) -> Option<Cow<'_, str>> {
    if let Some((name, _)) = line.strip_prefix("static const SamplerState ").and_then(|rest| rest.split_once(" = ")) {
        return Some(format!("SamplerState {name} : register(s4);").into());
    }
    let is_list = line.contains("SamplerHeap[2048]") || line.contains("SamplerIndexArray :");
    (!is_list).then_some(line.into())
}
