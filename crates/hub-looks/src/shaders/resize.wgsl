// Makes the numbers of a layer finer, and keeps them between 0 and 6 if the layer before it left that to this one.

override AFTER: u32 = 0u;

struct Sizes {
    came: vec2<u32>,
    goes: vec2<u32>,
    groups: u32,
}

@group(0) @binding(0) var<uniform> sizes: Sizes;
@group(0) @binding(1) var<storage, read> first: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> made: array<vec4<f32>>;

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id >= vec3(sizes.goes, sizes.groups)) { return; }
    let from_ = (vec2<f32>(id.xy) + 0.5) * vec2<f32>(sizes.came) / vec2<f32>(sizes.goes) - 0.5;
    let whole = floor(from_);
    let part = from_ - whole;
    let last = vec2<i32>(sizes.came) - 1;
    let low = vec2<u32>(clamp(vec2<i32>(whole), vec2(0), last));
    let high = vec2<u32>(clamp(vec2<i32>(whole) + 1, vec2(0), last));
    let above = low.y * sizes.came.x;
    let below = high.y * sizes.came.x;
    let value = mix(
        mix(first[(above + low.x) * sizes.groups + id.z], first[(above + high.x) * sizes.groups + id.z], part.x),
        mix(first[(below + low.x) * sizes.groups + id.z], first[(below + high.x) * sizes.groups + id.z], part.x),
        part.y,
    );
    let here = (id.y * sizes.goes.x + id.x) * sizes.groups + id.z;
    made[here] = select(value, clamp(value, vec4(0.0), vec4(6.0)), AFTER == 1u);
}
