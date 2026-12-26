// Makes the picture as small as the network wants it. Every place gets the average of all that it covers.

struct Sizes {
    goes: vec2<u32>,
}

@group(0) @binding(0) var<uniform> sizes: Sizes;
@group(0) @binding(1) var picture: texture_2d<f32>;
@group(0) @binding(2) var between: sampler;
@group(0) @binding(3) var<storage, read_write> made: array<vec4<f32>>;

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= sizes.goes) { return; }
    let size = vec2<f32>(sizes.goes);
    let steps = clamp(ceil(vec2<f32>(textureDimensions(picture)) / size / 2.0), vec2(1.0), vec2(4.0));
    var sum = vec3(0.0);
    for (var y = 0.5; y < steps.y; y += 1.0) {
        for (var x = 0.5; x < steps.x; x += 1.0) {
            let at = (vec2<f32>(id.xy) + vec2(x, y) / steps) / size;
            sum += textureSampleLevel(picture, between, at, 0.0).rgb;
        }
    }
    made[id.y * sizes.goes.x + id.x] = vec4(sum / (steps.x * steps.y), 0.0);
}
