// What moons and planets have in common. `view.wgsl` of `hub-earth` goes before it.
struct Spot {
    uv: vec2f,
    dx: vec2f,
    dy: vec2f,
}

// Where a direction lies on a map, without a seam at its edges.
fn spot(n: vec3f, turn: f32) -> Spot {
    let u = atan2(n.y, n.x) / (2.0 * PI) + 0.5 + turn;
    let v = acos(clamp(n.z, -1.0, 1.0)) / PI;
    let a = vec2f(fract(u), v);
    let b = vec2f(fract(u + 0.5), v);
    let near = abs(dpdx(a.x)) + abs(dpdy(a.x)) < abs(dpdx(b.x)) + abs(dpdy(b.x)) + 1e-4;
    let ax = dpdx(a); let ay = dpdy(a); let bx = dpdx(b); let by = dpdy(b);
    return Spot(a, select(bx, ax, near), select(by, ay, near));
}

fn noise(p: vec3f) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    return mix(
        mix(mix(hash(i), hash(i + vec3f(1.0, 0.0, 0.0)), u.x), mix(hash(i + vec3f(0.0, 1.0, 0.0)), hash(i + vec3f(1.0, 1.0, 0.0)), u.x), u.y),
        mix(mix(hash(i + vec3f(0.0, 0.0, 1.0)), hash(i + vec3f(1.0, 0.0, 1.0)), u.x), mix(hash(i + vec3f(0.0, 1.0, 1.0)), hash(i + vec3f(1.0, 1.0, 1.0)), u.x), u.y),
        u.z);
}

// How much of a pixel a ball without air covers.
fn covers(eye: vec3f, ray: vec3f) -> f32 {
    let away = length(eye - ray * dot(eye, ray)) - 1.0;
    let pixel = view.pixel * view.high * max(-dot(eye, ray), 0.1);
    return clamp(0.5 - away / pixel, 0.0, 1.0);
}

fn tone(x: vec3f) -> vec3f {
    let y = x * (2.51 * x + 0.03) / (x * (2.43 * x + 0.59) + 0.14);
    return pow(clamp(y, vec3f(0.0), vec3f(1.0)), vec3f(1.0 / 2.2));
}

// Makes colours for the eye. Half a step of noise hides the steps between dark ones.
fn developed(light: vec3f, at: vec2f, cover: f32) -> vec4f {
    let grain = (hash(vec3f(at, fract(view.life) * 61.0)) - 0.5) / 255.0;
    return vec4f(tone(light) + grain * cover, cover);
}
