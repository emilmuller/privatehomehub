// What clouds are made of: a block of noise that goes on on every side where it began.
@group(0) @binding(0) var block: texture_storage_3d<rgba8unorm, write>;

fn scatter(p: vec3i, every: i32) -> vec3f {
    var v = vec3u(((p % every) + every) % every) * 1664525u + 1013904223u;
    v.x += v.y * v.z; v.y += v.z * v.x; v.z += v.x * v.y;
    v ^= v >> vec3u(16u);
    v.x += v.y * v.z; v.y += v.z * v.x; v.z += v.x * v.y;
    return vec3f(v >> vec3u(8u)) / 16777215.0;
}

fn smooth_noise(at: vec3f, every: i32) -> f32 {
    let p = at * f32(every);
    let i = vec3i(floor(p));
    let f = fract(p);
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    var sum = 0.0;
    for (var n = 0; n < 8; n++) {
        let c = vec3i(n & 1, (n >> 1) & 1, (n >> 2) & 1);
        let slope = normalize(scatter(i + c, every) * 2.0 - 1.0 + 1e-4);
        let w = mix(1.0 - u, u, vec3f(c));
        sum += dot(slope, f - vec3f(c)) * w.x * w.y * w.z;
    }
    return sum;
}

// 1 in the middle of a bubble, 0 between them.
fn bubbles(at: vec3f, every: i32) -> f32 {
    let p = at * f32(every);
    let i = vec3i(floor(p));
    let f = fract(p);
    var nearest = 1.0;
    for (var x = -1; x <= 1; x++) {
        for (var y = -1; y <= 1; y++) {
            for (var z = -1; z <= 1; z++) {
                let c = vec3i(x, y, z);
                let away = vec3f(c) + scatter(i + c + 71, every) - f;
                nearest = min(nearest, dot(away, away));
            }
        }
    }
    return 1.0 - sqrt(nearest);
}

fn many_bubbles(at: vec3f, every: i32) -> f32 {
    return bubbles(at, every) * 0.625 + bubbles(at, every * 2) * 0.25 + bubbles(at, every * 4) * 0.125;
}

fn waves(at: vec3f, every: i32, octaves: i32) -> f32 {
    var sum = 0.0;
    var size = 0.5;
    var many = every;
    for (var i = 0; i < octaves; i++) {
        sum += smooth_noise(at, many) * size;
        many *= 2;
        size *= 0.52;
    }
    return clamp(sum * 1.25 + 0.5, 0.0, 1.0);
}

@compute @workgroup_size(4, 4, 4)
fn fill(@builtin(global_invocation_id) id: vec3u) {
    let at = (vec3f(id) + 0.5) / vec3f(textureDimensions(block));
    let soft = waves(at, 4, 5);
    let round = many_bubbles(at, 4);
    // Soft where it is thin and round where it is thick, as in the clouds of Horizon Zero Dawn.
    let body = clamp((soft - (1.0 - round) * 0.75) / (1.0 - (1.0 - round) * 0.75) + 0.12, 0.0, 1.0);
    textureStore(block, id, vec4f(body, many_bubbles(at, 8), waves(at + 0.37, 3, 6), many_bubbles(at + 0.61, 14)));
}
