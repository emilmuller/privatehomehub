// A layer of the network in which every channel is only mixed with itself. The weights begin with what is added.

override WINDOW: u32 = 3u;
override STEP: u32 = 1u;
override EDGE: u32 = 1u;

struct Sizes {
    came: vec2<u32>,
    goes: vec2<u32>,
    groups: u32,
}

@group(0) @binding(0) var<uniform> sizes: Sizes;
@group(0) @binding(1) var<storage, read> first: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> weights: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> made: array<vec4<f32>>;

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id >= vec3(sizes.goes, sizes.groups)) { return; }
    var sum = weights[id.z];
    for (var row = 0u; row < WINDOW; row++) {
        for (var column = 0u; column < WINDOW; column++) {
            let from_ = vec2<i32>(id.xy * STEP + vec2(column, row)) - i32(EDGE);
            if any(from_ < vec2(0)) || any(from_ >= vec2<i32>(sizes.came)) { continue; }
            let place = u32(from_.y) * sizes.came.x + u32(from_.x);
            sum += weights[(row * WINDOW + column + 1u) * sizes.groups + id.z] * first[place * sizes.groups + id.z];
        }
    }
    made[(id.y * sizes.goes.x + id.x) * sizes.groups + id.z] = clamp(sum, vec4(0.0), vec4(6.0));
}
