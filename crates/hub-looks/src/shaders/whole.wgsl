struct Place {
    @builtin(position) at: vec4<f32>,
    // From the upper left corner of the picture to the lower right one.
    @location(0) uv: vec2<f32>,
}

// One triangle that is larger than the picture, so that no line runs through its middle.
@vertex
fn corner(@builtin(vertex_index) index: u32) -> Place {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return Place(vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0), uv);
}
