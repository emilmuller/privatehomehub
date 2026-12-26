@group(0) @binding(0) var larger: texture_2d<f32>;

@vertex
fn corner(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    return vec4f(vec2f(f32((index << 1u) & 2u), f32(index & 2u)) * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn picture(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let from_ = vec2i(at.xy) * 2;
    let last = vec2i(textureDimensions(larger)) - 1;
    return (textureLoad(larger, min(from_, last), 0) + textureLoad(larger, min(from_ + vec2i(1, 0), last), 0)
        + textureLoad(larger, min(from_ + vec2i(0, 1), last), 0) + textureLoad(larger, min(from_ + 1, last), 0)) / 4.0;
}
