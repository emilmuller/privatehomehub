// The earth itself, with its air and the sun.
@group(0) @binding(1) var around: sampler;
@group(0) @binding(2) var day_light: texture_2d<f32>;
@group(0) @binding(3) var day_colour: texture_2d<f32>;
@group(0) @binding(4) var night: texture_2d<f32>;
@group(0) @binding(5) var clouds: texture_2d<f32>;

const HIGH = vec2f(8.5, 1.5) / 6371.0 * THICKER;
const TOP = 1.0 + 95.0 / 6371.0 * THICKER;
const RAYLEIGH = vec3f(36.95, 86.0, 210.9) / THICKER;
const MIE = 18.0 / THICKER;
const SUN = 21.0;

// How much air lies between a height and space, in the direction of a cosine (Schüler's approximation of the Chapman function).
fn air(height: f32, high: f32, c: f32) -> f32 {
    let x = 1.0 / high;
    let h = height / high;
    let r = sqrt(x + h);
    if c >= 0.0 {
        return r / (r * c + 1.0) * exp(-h) * high;
    }
    let x0 = sqrt(max(1.0 - c * c, 0.0)) * (x + h);
    let r0 = sqrt(x0);
    return (2.0 * r0 * exp(min(x - x0, 60.0)) - r / (1.0 - r * c) * exp(-h)) * high;
}

fn sunlight(p: vec3f) -> vec3f {
    let r = length(p);
    let c = dot(p, view.sun) / r;
    let height = max(r - 1.0, 0.0);
    let rayleigh = air(height, HIGH.x, c);
    let mie = air(height, HIGH.y, c);
    return exp(-min(RAYLEIGH * rayleigh + MIE * 1.1 * mie, vec3f(60.0)));
}

struct Air {
    light: vec3f,
    through: vec3f,
}

fn through_air(eye: vec3f, ray: vec3f, near: f32, far: f32, steps: i32) -> Air {
    let part = (far - near) / f32(steps);
    let mu = dot(ray, view.sun);
    let phase_r = 3.0 / (16.0 * PI) * (1.0 + mu * mu);
    let g = 0.76;
    let phase_m = 3.0 / (8.0 * PI) * ((1.0 - g * g) * (1.0 + mu * mu)) / ((2.0 + g * g) * pow(1.0 + g * g - 2.0 * g * mu, 1.5));
    var depth = vec2f(0.0);
    var light = vec3f(0.0);
    for (var i = 0; i < steps; i++) {
        let p = eye + ray * (near + part * (f32(i) + 0.5));
        let height = max(length(p) - 1.0, 0.0);
        let here = exp(-height / HIGH) * part;
        depth += here;
        let seen = exp(-(RAYLEIGH * depth.x + MIE * 1.1 * depth.y));
        light += seen * sunlight(p) * (RAYLEIGH * phase_r * here.x + MIE * phase_m * here.y);
    }
    return Air(light * SUN, exp(-(RAYLEIGH * depth.x + MIE * 1.1 * depth.y)));
}

struct Spot {
    uv: vec2f,
    dx: vec2f,
    dy: vec2f,
}

fn spot(n: vec3f, turn: f32) -> Spot {
    let u = atan2(n.y, n.x) / (2.0 * PI) + 0.5 + turn;
    let v = acos(clamp(n.z, -1.0, 1.0)) / PI;
    let a = vec2f(fract(u), v);
    let b = vec2f(fract(u + 0.5), v);
    let near = abs(dpdx(a.x)) + abs(dpdy(a.x)) < abs(dpdx(b.x)) + abs(dpdy(b.x)) + 1e-4;
    let ax = dpdx(a); let ay = dpdy(a); let bx = dpdx(b); let by = dpdy(b);
    return Spot(a, select(bx, ax, near), select(by, ay, near));
}

// How much light comes from there, which `finish.wgsl` makes a picture of.
@fragment
fn ball(in: Corner) -> @location(0) vec4f {
    let eye = view.eye;
    let sun = view.sun;
    let ray = ray_to(in.at);

    let ground = meets(eye, ray, 1.0);
    let sky = meets(eye, ray, TOP);
    let hits = ground.x < ground.y && ground.x > 0.0;

    // How large a sample has to be comes from the neighbours, so this is worked out before the ways part.
    let n = normalize(eye + ray * select(max(-dot(eye, ray), 0.0), ground.x, hits));
    let land = spot(n, 0.0);
    let cloud = spot(n, view.drift);

    var light = vec3f(0.0);
    var far = 1e9;
    if hits {
        far = ground.x;
        let up = dot(n, sun);
        let small = textureSampleGrad(day_colour, around, land.uv, land.dx, land.dy).rgb;
        let fine = textureSampleGrad(day_light, around, land.uv, land.dx, land.dy).r;
        var colour = pow(max(small + fine - dot(small, vec3f(0.2126, 0.7152, 0.0722)), vec3f(0.0)), vec3f(2.2));
        let water = smoothstep(0.004, 0.03, colour.b - colour.r * 1.25) * smoothstep(0.35, 0.1, colour.r);
        colour = mix(colour * 1.15, colour * vec3f(0.42, 0.62, 0.72) + vec3f(0.0, 0.0035, 0.010), water);

        // Which way the sun lies on the map, for the shadows of the clouds.
        let east = normalize(vec3f(-n.y, n.x, 1e-5));
        let north = cross(n, east);
        let slant = vec2f(dot(sun, east) / max(length(n.xy), 0.15), -dot(sun, north) * 2.0) / (2.0 * PI);
        let reach = 0.004 / max(up + 0.15, 0.15);
        let cover = textureSampleGrad(clouds, around, cloud.uv, cloud.dx, cloud.dy).r;
        let shade = textureSampleGrad(clouds, around, cloud.uv + slant * reach, cloud.dx * 2.0, cloud.dy * 2.0).r;
        let white = smoothstep(0.05, 0.85, cover);

        let direct = sunlight(n * 1.0002) * SUN * max(up, 0.0) / PI;
        let ambient = vec3f(0.035, 0.06, 0.11) * smoothstep(-0.20, 0.35, up) * SUN;
        light = colour * (direct * (1.0 - 0.8 * smoothstep(0.05, 0.8, shade)) + ambient * 0.4);

        // The sun on the sea.
        let between = normalize(sun - ray);
        let facing = max(dot(n, between), 0.0);
        let mirror = 0.02 + 0.98 * pow(1.0 - max(dot(between, -ray), 0.0), 5.0);
        light += direct * water * (1.0 - white) * mirror * (pow(facing, 40.0) * 4.0 + pow(facing, 300.0) * 30.0);

        // Clouds are lit a little longer than the ground below them, and in the last light they are red.
        let wrapped = max((up + 0.07) / 1.07, 0.0);
        let relief = clamp(1.0 + (cover - shade) * 1.5, 0.45, 1.35);
        let lit = sunlight(n * 1.0035) * SUN / PI * wrapped * 0.80 * relief + ambient * 0.62;
        light = mix(light, lit, white * 0.95);

        let dark = smoothstep(0.03, -0.15, up);
        let lamps = max(textureSampleGrad(night, around, land.uv, land.dx, land.dy).r - 0.05, 0.0) / 0.95;
        let glow = max(textureSampleGrad(night, around, land.uv, land.dx * 8.0, land.dy * 8.0).r - 0.05, 0.0) / 0.95;
        light += dark * (pow(lamps, 1.6) * vec3f(1.0, 0.70, 0.38) * 8.0 + pow(glow, 1.4) * vec3f(1.0, 0.46, 0.17) * 2.6) * (1.0 - 0.82 * white);
        light += dark * (colour * 0.05 + white * 0.010) * vec3f(0.42, 0.62, 1.0);
    } else {
        let glare = max(dot(ray, sun), 0.0);
        light = vec3f(1.0, 0.96, 0.9) * (pow(glare, 60000.0) * 80.0 + pow(glare, 1500.0) * 0.5 + pow(glare, 90.0) * 0.05);
    }

    if sky.x < sky.y && sky.y > 0.0 {
        // Straight down there is little air, and it changes evenly. Along the edge there is a lot.
        let steps = select(14, i32(mix(10.0, 5.0, smoothstep(0.2, 0.7, -dot(n, ray)))), hits);
        let air = through_air(eye, ray, max(sky.x, 0.0), min(far, sky.y), steps);
        // From straight above, the eye looks through the blue of the air more than this can.
        let clear = select(1.0, mix(1.0, 0.62, smoothstep(0.05, 0.45, -dot(n, ray))), hits);
        light = light * air.through + air.light * clear;
        // The faint green line of the upper air, which gives off light of its own at night.
        if !hits {
            let height = (length(eye - ray * dot(eye, ray)) - 1.0) * 6371.0 / THICKER;
            light += vec3f(0.35, 0.75, 0.45) * 0.028 * exp(-pow((height - 62.0) / 16.0, 2.0)) * smoothstep(0.15, -0.25, dot(n, sun));
        }
    }
    return vec4f(light, 1.0);
}
