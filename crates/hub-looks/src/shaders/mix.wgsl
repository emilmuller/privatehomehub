// One layer of the network: every number that comes out is a mix of the numbers around the same place.
//
// Numbers lie row after row, and for each place in groups of four channels. The weights begin with what is added at the
// end. Then come blocks of four by four, one for every pair of groups at every place of the window.

override WINDOW: u32 = 1u;
override STEP: u32 = 1u;
override EDGE: u32 = 0u;
// 0: there is only one thing to mix. 1: the second one has further channels. 2: the second one is added to the result.
override SECOND: u32 = 0u;
// 0: nothing. 1: between 0 and 6. 2: not below 0. 3: squeezed between 0 and 1.
override AFTER: u32 = 0u;

struct Sizes {
    came: vec2<u32>,
    goes: vec2<u32>,
    groups: u32,
    further: u32,
    made: u32,
    unused: u32,
}

@group(0) @binding(0) var<uniform> sizes: Sizes;
@group(0) @binding(1) var<storage, read> first: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> second: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> weights: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read_write> made: array<vec4<f32>>;

fn finished(value: vec4<f32>) -> vec4<f32> {
    if AFTER == 1u { return clamp(value, vec4(0.0), vec4(6.0)); }
    if AFTER == 2u { return max(value, vec4(0.0)); }
    if AFTER == 3u { return 1.0 / (1.0 + exp(-value)); }
    return value;
}

fn mixed(block: u32, value: vec4<f32>) -> vec4<f32> {
    return weights[block] * value.x + weights[block + 1u] * value.y
        + weights[block + 2u] * value.z + weights[block + 3u] * value.w;
}

// Four groups at a time, because reading a number once and using it four times is much faster.
@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let group = id.z * 4u;
    if id.x >= sizes.goes.x || id.y >= sizes.goes.y || group >= sizes.made { return; }
    let last = sizes.made - 1u;
    let groups = vec4(group, min(group + 1u, last), min(group + 2u, last), min(group + 3u, last));
    let further = select(0u, sizes.further, SECOND == 1u);
    let all = sizes.groups + further;

    var a = weights[groups.x];
    var b = weights[groups.y];
    var c = weights[groups.z];
    var d = weights[groups.w];
    for (var row = 0u; row < WINDOW; row++) {
        for (var column = 0u; column < WINDOW; column++) {
            let from_ = vec2<i32>(id.xy * STEP + vec2(column, row)) - i32(EDGE);
            if any(from_ < vec2(0)) || any(from_ >= vec2<i32>(sizes.came)) { continue; }
            let place = u32(from_.y) * sizes.came.x + u32(from_.x);
            let window = (row * WINDOW + column) * sizes.made;
            let blocks = vec4(sizes.made) + (vec4(window) + groups) * all * 4u;
            for (var i = 0u; i < sizes.groups; i++) {
                let value = first[place * sizes.groups + i];
                a += mixed(blocks.x + i * 4u, value);
                b += mixed(blocks.y + i * 4u, value);
                c += mixed(blocks.z + i * 4u, value);
                d += mixed(blocks.w + i * 4u, value);
            }
            for (var i = 0u; i < further; i++) {
                let value = second[place * further + i];
                let at = (sizes.groups + i) * 4u;
                a += mixed(blocks.x + at, value);
                b += mixed(blocks.y + at, value);
                c += mixed(blocks.z + at, value);
                d += mixed(blocks.w + at, value);
            }
        }
    }

    let here = (id.y * sizes.goes.x + id.x) * sizes.made;
    if SECOND == 2u {
        a += second[here + groups.x];
        b += second[here + groups.y];
        c += second[here + groups.z];
        d += second[here + groups.w];
    }
    made[here + groups.x] = finished(a);
    if group + 1u <= last { made[here + groups.y] = finished(b); }
    if group + 2u <= last { made[here + groups.z] = finished(c); }
    if group + 3u <= last { made[here + groups.w] = finished(d); }
}
