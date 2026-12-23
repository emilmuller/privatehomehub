// The earth has the radius 1. The north pole lies on z, and the meridian of Greenwich on x.
struct View {
    eye: vec3f,
    // Half of what fits into the picture upwards at the distance 1.
    high: f32,
    right: vec3f,
    // The same sidewards.
    wide: f32,
    up: vec3f,
    // Seconds, for what moves by itself.
    life: f32,
    ahead: vec3f,
    // How far the clouds have moved, in turns.
    drift: f32,
    sun: vec3f,
    light: f32,
    // Where the middle of the earth is in the picture.
    middle: vec2f,
    // How large a pixel is, compared to the height of the picture.
    pixel: f32,
    // How far the sky has turned, in radians.
    turned: f32,
}

@group(0) @binding(0) var<uniform> view: View;
const PI = 3.14159265;
// Air reaches higher here than it does, because nobody would see it otherwise.
const THICKER = 1.9;

struct Corner {
    @builtin(position) position: vec4f,
    @location(0) at: vec2f,
}

@vertex
fn corner(@builtin(vertex_index) index: u32) -> Corner {
    let at = vec2f(f32((index << 1u) & 2u), f32(index & 2u)) * 2.0 - 1.0;
    return Corner(vec4f(at, 0.0, 1.0), at);
}

// The way that the eye looks there.
fn ray_to(at: vec2f) -> vec3f {
    let across = (at - view.middle) * vec2f(view.wide, view.high);
    return normalize(view.ahead + view.right * across.x + view.up * across.y);
}

// Where a line meets a ball around the middle of the earth.
fn meets(from_: vec3f, along: vec3f, radius: f32) -> vec2f {
    let b = dot(from_, along);
    let c = dot(from_, from_) - radius * radius;
    let d = b * b - c;
    if d < 0.0 { return vec2f(1.0, -1.0); }
    return vec2f(-b - sqrt(d), -b + sqrt(d));
}

fn hash(p: vec3f) -> f32 {
    var q = fract(p * 0.1031);
    q += dot(q, q.zyx + 31.32);
    return fract((q.x + q.y) * q.z);
}
