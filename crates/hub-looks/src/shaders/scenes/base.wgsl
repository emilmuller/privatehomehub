// What all animated backgrounds share. They are painted small, because a background that is a little out of focus looks
// more real than a sharp one, and costs next to nothing.

struct Scene {
    size: vec2<f32>,
    // In seconds.
    time: f32,
    unused: f32,
}

@group(0) @binding(0) var<uniform> scene: Scene;

fn chance(place: vec2<f32>) -> f32 {
    var p = fract(vec3(place.xyx) * vec3(0.1031, 0.1030, 0.0973));
    p += dot(p, p.yzx + 33.33);
    return fract((p.x + p.y) * p.z);
}

fn two_chances(place: vec2<f32>) -> vec2<f32> {
    return vec2(chance(place), chance(place + 71.7));
}

// Hills between 0 and 1, about as wide as 1.
fn hills(place: vec2<f32>) -> f32 {
    let whole = floor(place);
    let part = place - whole;
    let t = part * part * (3.0 - 2.0 * part);
    return mix(
        mix(chance(whole), chance(whole + vec2(1.0, 0.0)), t.x),
        mix(chance(whole + vec2(0.0, 1.0)), chance(whole + vec2(1.0, 1.0)), t.x),
        t.y,
    );
}

fn clouds(place: vec2<f32>, layers: i32) -> f32 {
    var p = place;
    var sum = 0.0;
    var weight = 0.5;
    for (var i = 0; i < layers; i++) {
        sum += hills(p) * weight;
        p = mat2x2<f32>(1.6, 1.2, -1.2, 1.6) * p + 3.7;
        weight *= 0.5;
    }
    return sum;
}

@fragment
fn paint(place: Place) -> @location(0) vec4<f32> {
    let aspect = scene.size.x / scene.size.y;
    // To the right and up, with 1 as the height of the picture.
    let at = vec2(place.uv.x * aspect, 1.0 - place.uv.y);
    return vec4(max(seen(at, aspect), vec3(0.0)), 1.0);
}
