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
@group(0) @binding(1) var around: sampler;
@group(0) @binding(2) var day_light: texture_2d<f32>;
@group(0) @binding(3) var day_colour: texture_2d<f32>;
@group(0) @binding(4) var night: texture_2d<f32>;
@group(0) @binding(5) var clouds: texture_2d<f32>;

struct Corner {
    @builtin(position) position: vec4f,
    @location(0) at: vec2f,
}

@vertex
fn corner(@builtin(vertex_index) index: u32) -> Corner {
    let at = vec2f(f32((index << 1u) & 2u), f32(index & 2u)) * 2.0 - 1.0;
    return Corner(vec4f(at, 0.0, 1.0), at);
}

const PI = 3.14159265;
const THICKER = 1.9;
const HIGH = vec2f(8.5, 1.5) / 6371.0 * THICKER;
const TOP = 1.0 + 95.0 / 6371.0 * THICKER;
const RAYLEIGH = vec3f(36.95, 86.0, 210.9) / THICKER;
const MIE = 18.0 / THICKER;
const SUN = 21.0;

// Where a line meets a ball around the middle of the earth.
fn meets(from_: vec3f, along: vec3f, radius: f32) -> vec2f {
    let b = dot(from_, along);
    let c = dot(from_, from_) - radius * radius;
    let d = b * b - c;
    if d < 0.0 { return vec2f(1.0, -1.0); }
    return vec2f(-b - sqrt(d), -b + sqrt(d));
}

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

fn hash(p: vec3f) -> f32 {
    var q = fract(p * 0.1031);
    q += dot(q, q.zyx + 31.32);
    return fract((q.x + q.y) * q.z);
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

fn tone(x: vec3f) -> vec3f {
    let y = x * (2.51 * x + 0.03) / (x * (2.43 * x + 0.59) + 0.14);
    return pow(clamp(y, vec3f(0.0), vec3f(1.0)), vec3f(1.0 / 2.2));
}

@fragment
fn picture(in: Corner) -> @location(0) vec4f {
    let eye = view.eye;
    let sun = view.sun;
    let across = (in.at - view.middle) * vec2f(view.wide, view.high);
    let ray = normalize(view.ahead + view.right * across.x + view.up * across.y);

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
    light += aurora(eye, ray, far, hash(vec3f(in.position.yx, 7.0)));

    // Half a step of noise hides the steps between dark colours.
    let grain = (hash(vec3f(in.position.xy, fract(view.life) * 61.0)) - 0.5) / 255.0;
    return vec4f(tone(light * view.light) + grain, 1.0);
}

struct Star {
    // Right ascension and declination, from -1 to 1.
    @location(0) place: vec2f,
    // Magnitude and colour index, from 0 to 1.
    @location(1) look: vec2f,
}

struct Speck {
    @builtin(position) position: vec4f,
    @location(0) at: vec2f,
    @location(1) light: vec3f,
}

@vertex
fn star(star: Star, @builtin(vertex_index) index: u32) -> Speck {
    let away = star.place.x * PI - view.turned;
    let north = star.place.y * PI / 2.0;
    let ray = vec3f(cos(north) * cos(away), cos(north) * sin(away), sin(north));
    let depth = dot(ray, view.ahead);
    let sky = meets(view.eye, ray, 1.0 + 40.0 / 6371.0 * THICKER);
    if depth <= 0.0 || (sky.x < sky.y && sky.y > 0.0) {
        return Speck(vec4f(0.0, 0.0, -1.0, 1.0), vec2f(0.0), vec3f(0.0));
    }
    let faint = star.look.x * 8.0 - 1.5;
    let bright = pow(10.0, -0.4 * (faint - 3.4));
    // The brightest ones are not only brighter but larger, as in a photo.
    let size = (1.5 + 1.5 * smoothstep(0.6, 18.0, bright)) * max(view.pixel, 1.0 / 1400.0);
    let at = vec2f(f32(index & 1u), f32(index >> 1u)) * 2.0 - 1.0;
    let place = vec2f(dot(ray, view.right) / view.wide, dot(ray, view.up) / view.high) / depth + view.middle;
    let warm = clamp(star.look.y * 2.5 - 0.4, -0.3, 1.8);
    let colour = mix(mix(vec3f(0.68, 0.80, 1.0), vec3f(1.0, 0.97, 0.92), smoothstep(-0.2, 0.55, warm)), vec3f(1.0, 0.74, 0.5), smoothstep(0.7, 1.7, warm));
    return Speck(
        vec4f(place + at * size * 4.0 * vec2f(view.high / view.wide, 1.0), 0.0, 1.0),
        at * 2.6,
        colour * (1.0 - exp(-pow(bright, 0.75) * 0.75)),
    );
}

@fragment
fn speck(in: Speck) -> @location(0) vec4f {
    let away = dot(in.at, in.at);
    return vec4f(in.light * (exp(-away * 3.0) + 0.05 * exp(-away * 0.7)), 0.0);
}
