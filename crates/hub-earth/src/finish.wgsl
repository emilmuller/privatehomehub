// Adds the northern lights, and makes colours for the eye from how much light there is. The lights are not part of
// `earth.wgsl` because it takes a while to get either ready, and both at the same time take half as long.
@group(0) @binding(1) var light: texture_2d<f32>;

fn noise(p: vec3f) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    return mix(
        mix(mix(hash(i), hash(i + vec3f(1.0, 0.0, 0.0)), u.x), mix(hash(i + vec3f(0.0, 1.0, 0.0)), hash(i + vec3f(1.0, 1.0, 0.0)), u.x), u.y),
        mix(mix(hash(i + vec3f(0.0, 0.0, 1.0)), hash(i + vec3f(1.0, 0.0, 1.0)), u.x), mix(hash(i + vec3f(0.0, 1.0, 1.0)), hash(i + vec3f(1.0, 1.0, 1.0)), u.x), u.y),
        u.z);
}

// The lights around the magnetic poles, in thin curtains that reach up from about 100 kilometres.
fn aurora(eye: vec3f, ray: vec3f, far: f32, chance: f32) -> vec3f {
    const POLE = vec3f(0.0481, -0.1545, 0.9868);
    // What stands behind the edge of the earth sinks into the air there.
    let above = (length(eye - ray * dot(eye, ray)) - 1.0) * 6371.0 / THICKER;
    let behind = smoothstep(10.0, 150.0, above);
    var light = vec3f(0.0);
    for (var side = 0; side < 2; side++) {
        // Most of the picture is far from all of it, which one look at the middle of the curtains says, and the ground hides
        // the ones on the other side.
        let middle = meets(eye, ray, 1.0 + 162.0 / 6371.0 * THICKER);
        let there = eye + ray * select(middle.x, middle.y, side == 1);
        let is_near = abs(abs(dot(normalize(there), POLE)) - sin(1.17)) < 0.16 && dot(there, view.sun) < 0.08;
        let is_open = side == 0 || far > 1e8;
        let steps = select(0, 9, is_open && (middle.x > middle.y || is_near));
        for (var i = 0; i < steps; i++) {
            let up = (f32(i) + chance) / 9.0;
            let shell = meets(eye, ray, 1.0 + mix(95.0, 230.0, up) / 6371.0 * THICKER);
            if shell.x > shell.y { continue; }
            let t = select(shell.x, shell.y, side == 1);
            if t < 0.0 || t > far { continue; }
            let p = normalize(eye + ray * t);
            let dark = smoothstep(0.02, -0.22, dot(p, view.sun));
            let latitude = asin(dot(p, POLE));
            let from_oval = abs(latitude) - 1.17;
            if dark * step(abs(from_oval), 0.2) == 0.0 { continue; }
            let q = p * 7.0;
            let slow = view.life * 0.035;
            let bend = (noise(q + vec3f(slow, 0.0, slow * 0.6)) - 0.5) * 0.13 + (noise(q * 3.1 - vec3f(0.0, slow * 1.7, 0.0)) - 0.5) * 0.045;
            let first = exp(-pow((from_oval + bend) / 0.011, 2.0)) * 0.55;
            let second = exp(-pow((from_oval - 0.045 - bend * 0.8) / 0.016, 2.0)) * 0.3;
            let veil = exp(-pow((from_oval + bend * 0.7) / 0.045, 2.0)) * 0.26;
            let patches = smoothstep(0.22, 0.80, noise(p * 4.0 + vec3f(slow * 0.8, 3.0, 0.0)));
            let rays = 0.35 + 1.3 * noise(p * 90.0 + vec3f(slow * 9.0, 0.0, 0.0)) * noise(p * 23.0 - vec3f(0.0, slow * 4.0, 0.0)) * 1.6;
            let colour = mix(vec3f(0.16, 1.0, 0.50), vec3f(0.55, 0.24, 0.85), smoothstep(0.2, 0.9, up));
            light += colour * (first + second + veil) * patches * rays * dark * mix(1.0, 0.16, up) * select(1.0, behind, side == 1);
        }
    }
    return light * 0.052;
}

fn tone(x: vec3f) -> vec3f {
    let y = x * (2.51 * x + 0.03) / (x * (2.43 * x + 0.59) + 0.14);
    return pow(clamp(y, vec3f(0.0), vec3f(1.0)), vec3f(1.0 / 2.2));
}

@fragment
fn finish(in: Corner) -> @location(0) vec4f {
    let ray = ray_to(in.at);
    let ground = meets(view.eye, ray, 1.0);
    let far = select(1e9, ground.x, ground.x < ground.y && ground.x > 0.0);
    let all = textureLoad(light, vec2i(in.position.xy), 0).rgb
        + aurora(view.eye, ray, far, hash(vec3f(in.position.yx, 7.0)));
    // Half a step of noise hides the steps between dark colours.
    let grain = (hash(vec3f(in.position.xy, fract(view.life) * 61.0)) - 0.5) / 255.0;
    return vec4f(tone(all * view.light) + grain, 1.0);
}
