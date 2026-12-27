struct View {
    // Of the picture, in pixels.
    size: vec2f,
    // How far down the horizon is, from 0 to 1. What is below it is the same once more, as in a lake.
    horizon: f32,
    // How many pixels a dot of the window has.
    dot: f32,
    // Seconds, for what moves by itself.
    life: f32,
    // Counts how often clouds were painted. Each time it is the turn of one dot out of four, see `weave.wgsl`.
    turn: f32,
    // How far the eye opens in this light.
    eye: f32,
    // 0 by day, 1 when it is as dark as it gets.
    night: f32,
    // Where it is in the picture, and how high it really stands in radians. Then how far the moon leans to the right.
    sun: vec4f,
    // Where it is in the picture, how much of it is lit, and from where, in radians from its right side upwards.
    moon: vec4f,
    // How much of the sky is covered, from 0 to 1: low, middle and high clouds. Then how heavy they are.
    clouds: vec4f,
    // How far the low and the high clouds have moved.
    drift: vec4f,
    // Rain and snow from 0 to 1, how far they fall aside for each step down, and how much the wind changes.
    falls: vec4f,
    // Lightning: where it is from left to right, and how bright. The third is empty, and the last one is the fog,
    // from 0 to 1.
    flash: vec4f,
    // Glass in front of the sky: left, top, right and bottom in pixels.
    glass: vec4f,
    // How round its corners are in pixels. Then how much darker it is behind words, from 0 to 1, and how far the
    // words reach, from 0 to 1 to the right and down.
    round: f32,
    shade: f32,
    words: vec2f,
    // How strong the northern lights are, from 0 to 1. The rest is empty.
    aurora: vec4f,
    // How much a dot takes on when it is its turn, and when it is not, from 0 to 1. The rest is what was there before.
    // First for the clouds, then for the northern lights.
    weave: vec4f,
}

@group(0) @binding(0) var<uniform> view: View;

const PI = 3.14159265;
// What the picture shows at its top, in radians over the horizon.
const HIGHEST = 1.15;
// How wide the eye sees the clouds.
const LENS = 1.32;

// Which one of four dots has its turn.
fn whose_turn() -> vec2f {
    let turn = u32(view.turn) & 3u;
    return vec2f(f32((turn ^ (turn >> 1u)) & 1u), f32(turn & 1u));
}

// The dot of the sheet that one of the fresh dots is for. The sheet has half of the dots of the picture in a line, and
// four times as many as there are fresh ones.
fn dot_of(fresh: vec4f) -> vec2f {
    return floor(fresh.xy) * 2.0 + whose_turn();
}

fn place_of(dot: vec2f) -> vec2f {
    return (dot + 0.5) / ceil(view.size * 0.5);
}

struct Corner {
    @builtin(position) position: vec4f,
    // From 0 to 1, rightwards and down.
    @location(0) at: vec2f,
}

// The corners of a triangle that covers the whole picture.
fn covers(index: u32) -> Corner {
    let at = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return Corner(vec4f(at.x * 2.0 - 1.0, 1.0 - at.y * 2.0, 0.0, 1.0), at);
}

@vertex
fn corner(@builtin(vertex_index) index: u32) -> Corner {
    return covers(index);
}

fn aspect() -> f32 {
    return view.size.x / view.size.y;
}

// 0 at the horizon and 1 at the top.
fn up(at: vec2f) -> f32 {
    return abs(view.horizon - at.y) / view.horizon;
}

// Low things get more room than they have, because everything beautiful happens there.
fn height_of(up: f32) -> f32 {
    return HIGHEST * pow(up, 1.3);
}

fn saturate(x: f32) -> f32 {
    return clamp(x, 0.0, 1.0);
}

fn shares(x: f32, from_: f32, to: f32) -> f32 {
    return saturate((x - from_) / (to - from_));
}

// How much of the sky is one grey cover.
fn closed() -> f32 {
    return smoothstep(0.60, 0.88, view.clouds.x);
}

// Under a closed cover, no colour of the sky gets here.
fn below_cover(light: vec3f) -> vec3f {
    let grey = dot(light, vec3f(0.25, 0.50, 0.25)) * mix(1.35, 0.62, view.clouds.w);
    return mix(light, grey * vec3f(0.88, 1.0, 1.16), closed() * 0.94);
}

fn hash(p: vec2f) -> vec4f {
    var q = fract(vec4f(p.xyxy) * vec4f(0.1031, 0.1030, 0.0973, 0.1099));
    q += dot(q, q.wzxy + 33.33);
    return fract((q.xxyz + q.yzzw) * q.zywx);
}
