// What everything about a photograph begins with. Places in it go from 0 to 1, to the right and down.

struct Layer {
    // The square at the upper left of the photograph, and how much of it is already outside.
    first: vec2f,
    gone: vec2f,
    // How many squares there are from the left to the right, and in all layers before this one.
    across: f32,
    before: f32,
    // How many of them are as high as the photograph.
    many: f32,
    // From 0 far away to 1 close by.
    near: f32,
}

struct Shown {
    // The part of the photograph to be seen: where it begins, and how large it is.
    part: vec4f,
    // How much there is of northern lights, clouds, mist and snow.
    air: vec4f,
    // How much water, twigs and lamps move, and how long already.
    gives: vec4f,
    // How far the waves have come: the large ones, and the small ones that run across them.
    waves: vec4f,
    // How far down the water begins, how wide the photograph is for its height, how far the clouds have come, and how
    // much of the photograph is on one line of the picture.
    lies: vec4f,
    snow: array<Layer, 6>,
}

@group(0) @binding(0) var<uniform> shown: Shown;

struct Corner {
    @builtin(position) place: vec4f,
    @location(0) at: vec2f,
}

@vertex
fn corner(@builtin(vertex_index) index: u32) -> Corner {
    let at = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return Corner(vec4f(at.x * 2.0 - 1.0, 1.0 - at.y * 2.0, 0.0, 1.0), at);
}

fn chance(cell: vec2f) -> f32 {
    var p = fract(vec3f(cell.xyx) * 0.1031);
    p += dot(p, p.yzx + 33.33);
    return fract((p.x + p.y) * p.z);
}

fn chances(cell: vec2f) -> vec2f {
    return vec2f(chance(cell), chance(cell + 71.7));
}
