// A tiny summary of the picture for the processor: for every cell of a coarse grid the colour of people in it, how much
// of the cell they fill, and how bright the room is there.

struct Sizes {
    came: vec2<u32>,
    goes: vec2<u32>,
}

@group(0) @binding(0) var<uniform> sizes: Sizes;
@group(0) @binding(1) var found: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> cells: array<vec4<f32>>;

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= sizes.goes) { return; }
    let from_ = id.xy * sizes.came / sizes.goes;
    let to = (id.xy + 1u) * sizes.came / sizes.goes;
    var people = vec4(0.0);
    var room = vec2(0.0);
    for (var y = from_.y; y < to.y; y++) {
        for (var x = from_.x; x < to.x; x++) {
            let one = textureLoad(found, vec2(x, y), 0);
            people += vec4(one.rgb * one.a, one.a);
            room += vec2(dot(one.rgb, vec3(0.2126, 0.7152, 0.0722)), 1.0) * (1.0 - one.a);
        }
    }
    let count = f32((to.x - from_.x) * (to.y - from_.y));
    let index = (id.y * sizes.goes.x + id.x) * 2u;
    cells[index] = vec4(people.rgb / max(people.a, 1e-3), people.a / count);
    cells[index + 1u] = vec4(room.x / max(room.y, 1e-3), 0.0, 0.0, 0.0);
}
