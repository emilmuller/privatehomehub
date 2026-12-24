// A piece of land under a sky, painted from a description: ridges behind each other in the mist, with trees, water, a
// town or a palace, and whatever falls, rises or glows there. `land.rs` has the same description in Rust.
struct Land {
    // The sky from above down to the horizon. The numbers behind the colors are how many stars, how much of the northern
    // lights, and how many clouds.
    high: vec4f,
    middle: vec4f,
    low: vec4f,
    // Where the sun or the moon is, how large it is, and how far its light reaches.
    orb: vec4f,
    // Its color, and how much of it is lit.
    shine: vec4f,
    // The ridges furthest away and closest, with how many there are, and how steep.
    far: vec4f,
    near: vec4f,
    // The ground right in front, and how high the horizon is.
    ground: vec4f,
    // Two colors that trees have, how many there are, and which kind: 0 for firs and 1 for round ones.
    trees: vec4f,
    leaves: vec4f,
    // How much mist, snow and water there is, and how high the water stands.
    mist: vec4f,
    // What falls: its two colors, how much, and which kind: 0 snow, 1 petals, 2 leaves, 3 fireflies.
    falls: vec4f,
    falls_too: vec4f,
    // The color of lamps, and how many.
    lamps: vec4f,
    // Two colors for northern lights, fireworks and flowers.
    bright: vec4f,
    bright_too: vec4f,
    // What stands there: a town, a palace, a decorated tree. Then fireworks.
    built: vec4f,
    // Small lamps on the water, lanterns in the air, flowers in front. The last one gives every land its own shape.
    small: vec4f,
    // The width of the picture by its height, seconds, and where the pointer pulls it.
    frame: vec4f,
    // How far it has arrived, how close it is, how large a pixel is, and where what people should look at stands.
    way: vec4f,
}

@group(0) @binding(0) var<uniform> land: Land;

const TAU = 6.2831853;

struct Corner {
    @builtin(position) position: vec4f,
    @location(0) at: vec2f,
}

@vertex
fn corner(@builtin(vertex_index) index: u32) -> Corner {
    let at = vec2f(f32((index << 1u) & 2u), f32(index & 2u)) * 2.0 - 1.0;
    return Corner(vec4f(at, 0.0, 1.0), at);
}

fn chance(p: f32) -> f32 {
    var q = fract(p * 0.1031);
    q *= q + 33.33;
    return fract(q * (q + q));
}

fn chance2(p: vec2f) -> f32 {
    var q = fract(vec3f(p.xyx) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

fn chances(p: vec2f) -> vec2f {
    var q = fract(vec3f(p.xyx) * vec3f(0.1031, 0.1030, 0.0973));
    q += dot(q, q.yzx + 33.33);
    return fract((q.xx + q.yz) * q.zy);
}

fn wave(x: f32) -> f32 {
    let i = floor(x);
    let f = x - i;
    return mix(chance(i), chance(i + 1.0), f * f * (3.0 - 2.0 * f));
}

fn noise(p: vec2f) -> f32 {
    let i = floor(p);
    let f = p - i;
    let u = f * f * (3.0 - 2.0 * f);
    return mix(
        mix(chance2(i), chance2(i + vec2f(1.0, 0.0)), u.x),
        mix(chance2(i + vec2f(0.0, 1.0)), chance2(i + vec2f(1.0, 1.0)), u.x), u.y);
}

fn cloudy(p: vec2f) -> f32 {
    var q = p;
    var sum = 0.0;
    var part = 0.5;
    for (var i = 0; i < 5; i++) {
        sum += noise(q) * part;
        q = mat2x2f(1.6, 1.2, -1.2, 1.6) * q + 7.3;
        part *= 0.5;
    }
    return sum;
}

fn over(back: vec3f, front: vec3f, cover: f32) -> vec3f {
    return mix(back, front, clamp(cover, 0.0, 1.0));
}

// 1 inside of a shape and 0 outside, with an edge as wide as a pixel.
fn inside(away: f32) -> f32 {
    return clamp(0.5 - away / land.way.z, 0.0, 1.0);
}

// On which side the light is, from -1 to 1.
fn side_of(x: f32) -> f32 {
    return tanh((land.orb.x - x) * 2.5);
}

// Curtains of light that hang from high above and move all the time.
fn northern_lights(p: vec2f, time: f32) -> vec3f {
    let up = p.y - land.ground.w;
    if up < 0.02 { return vec3f(0.0); }
    let ray = normalize(vec3f((p.x - land.way.w * 1.25) * -0.75, up * 0.75 + 0.22, 1.25));
    var light = vec3f(0.0);
    var behind = 0.0;
    let jitter = chance2(p * 917.0 + fract(time));
    for (var i = 0; i < 38; i++) {
        let step = (f32(i) + jitter) / 38.0;
        // Each step is a plane a little higher up, so the pattern draws itself into a curtain.
        let high = 0.8 + pow(step, 1.35) * 1.15;
        let at = ray.xz / ray.y * high;
        let slow = time * 0.055;
        let bend = vec2f(noise(at * 0.55 + vec2f(slow, 0.0)), noise(at * 0.55 + vec2f(4.1, -slow * 0.8))) * 2.4;
        let fold = noise(at * vec2f(0.24, 1.05) + bend * vec2f(0.55, 0.9) + vec2f(slow * 0.7, 0.0));
        let curtain = pow(1.0 - abs(fold * 2.0 - 1.0), 11.0);
        // Rays that run through the curtains, much faster than the curtains themselves.
        let rays = 0.45 + 0.85 * noise(vec2f(dot(at, vec2f(2.7, 0.9)) * 3.0 + bend.x * 5.0 + time * 0.28, time * 0.35));
        behind = mix(behind, curtain * rays, 0.55);
        let green = mix(land.bright.rgb, land.bright_too.rgb, smoothstep(0.12, 0.85, step));
        light += green * behind * exp(-step * 2.6) * smoothstep(0.0, 0.10, step + 0.04);
    }
    let breath = 0.75 + 0.35 * noise(vec2f(p.x * 0.7 + time * 0.10, time * 0.13));
    // Darker between the curtains than it adds up to.
    return pow(light * 0.27, vec3f(1.35)) * 1.25 * breath * smoothstep(0.05, 0.40, up);
}

fn stars(p: vec2f, time: f32) -> f32 {
    var light = 0.0;
    for (var layer = 0; layer < 2; layer++) {
        let q = p * mix(13.0, 31.0, f32(layer)) + f32(layer) * 17.0;
        let cell = floor(q);
        let luck = chances(cell);
        let has = step(0.60, chance2(cell + 5.0));
        let away = length(q - cell - 0.2 - 0.6 * luck) / mix(13.0, 31.0, f32(layer));
        let bright = pow(luck.x, 4.0) * mix(1.3, 0.5, f32(layer)) + 0.10;
        let twinkle = 0.82 + 0.18 * sin(time * (0.7 + luck.y * 1.6) + luck.x * 40.0);
        light += has * bright * twinkle * exp(-pow(away / max(land.way.z * 0.85, 0.0011), 2.0));
    }
    return light;
}

fn sky(p: vec2f, time: f32) -> vec3f {
    let up = clamp((p.y - land.ground.w) / (1.05 - land.ground.w), 0.0, 1.0);
    var color = mix(land.low.rgb, land.middle.rgb, smoothstep(0.0, 0.42, up));
    color = mix(color, land.high.rgb, smoothstep(0.30, 1.0, up));

    let to = p - land.orb.xy;
    let away = length(to);
    let reach = land.orb.w;
    let haze = exp(-away * 3.2 / max(reach, 0.01)) * 0.55 + exp(-away * 1.25 / max(reach, 0.01)) * 0.35;
    color += land.shine.rgb * haze * min(reach, 1.0);

    if land.high.w > 0.0 {
        color += vec3f(0.86, 0.92, 1.0) * stars(p, time) * land.high.w * smoothstep(0.02, 0.5, up);
    }
    if land.middle.w > 0.0 { color += northern_lights(p, time) * land.middle.w; }

    // The disc, and with a moon the part of it that is in the dark.
    let size = land.orb.z;
    if size > 0.0 && away < size * 1.2 {
        let dark = length(to - vec2f(-size * 2.0 * land.shine.w, size * 0.25 * land.shine.w)) - size * 1.02;
        let lit = select(1.0, 1.0 - inside(dark), land.shine.w < 0.999);
        let spots = 1.0 - 0.22 * smoothstep(0.45, 0.7, cloudy(to / size * 1.7 + 3.0)) * step(land.shine.w, 0.998);
        color = over(color, mix(land.shine.rgb * 1.5, vec3f(1.5, 1.4, 1.2), 0.45 + 0.3 * smoothstep(size, 0.0, away)) * spots, smoothstep(size * 1.03, size * 0.94, away) * lit);
        color += land.shine.rgb * 0.25 * smoothstep(size * 1.2, size, away);
    }

    if land.low.w > 0.0 {
        // Long thin clouds that catch the light from below.
        let q = vec2f(p.x * 0.75 + time * 0.0045 + land.small.w * 3.7, p.y * 3.1);
        let shape = cloudy(q * 1.25 + vec2f(cloudy(q * 0.7) * 1.3, 0.0));
        let cover = smoothstep(0.48, 0.80, shape) * land.low.w * smoothstep(0.02, 0.25, up);
        let lit = exp(-away * 1.3) + 0.22;
        color = over(color, mix(land.middle.rgb, land.low.rgb + land.shine.rgb * lit, 0.75), cover * 0.8);
    }
    return color;
}

// How high a ridge is at a place. From 0 for gentle hills to 1 for steep mountains.
fn ridge(x: f32, steep: f32) -> f32 {
    var sum = 0.0;
    var part = 0.5;
    var q = x;
    for (var i = 0; i < 6; i++) {
        let plain = wave(q);
        let sharp = 1.0 - abs(plain * 2.0 - 1.0);
        sum += mix(plain, sharp, steep) * part;
        q = q * 2.07 + 13.7;
        part *= mix(0.30, 0.47, steep);
    }
    return sum;
}

struct Wood {
    color: vec3f,
    cover: f32,
}

// Trees in rows on a slope, from the back to the front. `foot` is how high the slope is here.
fn woods(p: vec2f, foot: f32, size: f32, seed: f32, is_round: bool) -> Wood {
    var all = Wood(vec3f(0.0), 0.0);
    let toward = side_of(p.x);
    let apart = size * select(0.27, 0.62, is_round);
    let step = size * select(0.31, 0.44, is_round);
    let first = max(ceil((foot - p.y) / step) - 1.0, 0.0);
    for (var next_row = 0; next_row < 5; next_row++) {
        // Only the rows that can reach up to here.
        let row = first + f32(next_row);
        let ground = foot - row * step;
        let q = p.x / apart + row * 0.37 + seed * 7.0;
        for (var next = -1; next < 2; next++) {
            let cell = floor(q) + f32(next);
            let luck = chances(vec2f(cell, seed * 31.0 + row));
            let own = chance2(vec2f(cell + 3.0, seed * 17.0 + row));
            let from_ = (q - cell - 0.5 - (luck.y - 0.5) * 0.7) * apart;
            let paint = mix(land.trees.rgb, land.leaves.rgb, own);
            if is_round {
                let wide = size * (0.27 + 0.42 * luck.x * luck.x);
                let to = vec2f(from_, p.y - ground - wide * 0.75) / wide;
                if dot(to, to) > 1.9 { continue; }
                // The crown is made of smaller balls, and each has its own light side.
                let leaf = noise(to * 3.1 + luck * 40.0) * 0.6 + noise(to * 7.5 + luck * 70.0) * 0.4;
                let edge = length(to * vec2f(0.94, 1.0 + 0.10 * to.y)) - 0.80 - (leaf - 0.5) * 0.52;
                let cover = inside(edge * wide);
                if cover <= 0.0 { continue; }
                let bump = noise(to * 3.1 + luck * 40.0 + vec2f(-0.35 * toward, -0.45)) * 0.6
                    + noise(to * 7.5 + luck * 70.0 + vec2f(-0.35 * toward, -0.45)) * 0.4;
                // The lower half is in the shade of its own crown.
                let lit = clamp(0.40 + 0.52 * to.y + 0.30 * to.x * toward + (leaf - bump) * 1.4, 0.04, 1.25);
                let bright = paint * (0.20 + 1.05 * lit) + land.shine.rgb * 0.10 * smoothstep(0.7, 1.2, lit) * land.orb.w;
                all = Wood(mix(all.color, bright, cover), max(all.cover, cover));
            } else {
                let tree = size * (0.42 + 0.80 * luck.x * luck.x);
                let along = (p.y - ground) / tree;
                if along < -0.3 || along > 1.0 { continue; }
                // Every step of branches is wide below and narrow above.
                let steps = 6.0 + floor(own * 3.0);
                let part = fract(along * steps + luck.y * 0.3);
                let ragged = (noise(vec2f(from_ / tree * 60.0, along * 34.0) + luck * 30.0) - 0.5) * 0.42;
                let wide = tree * 0.205 * pow(max(1.0 - along, 0.0), 0.92) * (1.12 - 0.52 * part);
                let away = abs(from_) - wide * (1.0 + ragged) + tree * 0.004;
                let cover = inside(away);
                if cover <= 0.0 { continue; }
                let side = from_ / max(wide, 0.001);
                let lit = 0.62 + 0.30 * side * toward + 0.32 * (1.0 - part) * abs(side) + ragged * 0.5;
                var needles = paint * clamp(lit, 0.2, 1.4);
                let lies = smoothstep(0.62, 0.20, part + (0.5 - abs(side)) * 0.35 + ragged * 0.9) * land.mist.y;
                let white = mix(land.far.rgb * 0.95, land.low.rgb * 0.62 + land.shine.rgb * 0.26, clamp(0.5 + 0.55 * side * toward, 0.0, 1.0));
                needles = mix(needles, white, lies * 0.85);
                all = Wood(mix(all.color, needles, cover), max(all.cover, cover));
            }
        }
    }
    return all;
}

fn box_(p: vec2f, half: vec2f) -> f32 {
    let d = abs(p) - half;
    return length(max(d, vec2f(0.0))) + min(max(d.x, d.y), 0.0);
}

// An arch over a door or a window, or with a tip that of a dome in Rajasthan.
fn dome(p: vec2f, wide: f32) -> f32 {
    let bulge = length(vec2f(p.x, p.y * 0.92 - wide * 0.18)) - wide;
    let q = vec2f(abs(p.x), p.y - wide * 0.95);
    let tip = max(q.x - wide * 0.34 * pow(clamp(1.0 - q.y / (wide * 0.62), 0.0, 1.0), 2.0), max(-q.y, q.y - wide * 0.62));
    let spike = box_(p - vec2f(0.0, wide * 1.85), vec2f(wide * 0.022, wide * 0.34));
    return max(min(min(bulge, tip), spike), -p.y - wide * 0.05);
}

// A pavilion with a dome on four pillars.
fn chhatri(p: vec2f, wide: f32) -> f32 {
    let roof = box_(p - vec2f(0.0, wide * 1.62), vec2f(wide * 1.32, wide * 0.10));
    let base = box_(p - vec2f(0.0, wide * 0.06), vec2f(wide * 1.22, wide * 0.10));
    var pillars = 1e3;
    for (var i = 0; i < 4; i++) {
        pillars = min(pillars, box_(p - vec2f((f32(i) - 1.5) * wide * 0.70, wide * 0.84), vec2f(wide * 0.075, wide * 0.80)));
    }
    return min(min(min(roof, base), pillars), dome(p - vec2f(0.0, wide * 1.66), wide));
}

struct Built {
    cover: f32,
    // How much of it is a lit window, and which one.
    glow: f32,
    shade: f32,
}

// Rows of arched windows, some of them dark.
fn arches(p: vec2f, apart: vec2f, size: vec2f, seed: f32, dark: f32) -> f32 {
    let cell = floor(p / apart);
    let q = p - (cell + 0.5) * apart;
    let arch = max(box_(q, size), length(q - vec2f(0.0, size.y - size.x * 1.35)) - size.x * 1.65);
    return inside(arch) * step(dark, chance2(cell + seed));
}

fn palace(p: vec2f, unit: f32) -> Built {
    // Two storeys on the water with wings, and pavilions on its corners.
    let x = abs(p.x);
    let q = vec2f(x, p.y);
    var away = box_(p - vec2f(0.0, unit * 0.9), vec2f(unit * 7.4, unit * 0.9));
    away = min(away, box_(p - vec2f(0.0, unit * 1.7), vec2f(unit * 4.3, unit * 1.45)));
    away = min(away, box_(p - vec2f(0.0, unit * 2.6), vec2f(unit * 1.9, unit * 1.7)));
    away = min(away, dome(p - vec2f(0.0, unit * 4.3), unit * 1.35));
    away = min(away, chhatri(q - vec2f(unit * 1.75, unit * 4.25), unit * 0.40));
    away = min(away, chhatri(q - vec2f(unit * 3.95, unit * 3.1), unit * 0.52));
    away = min(away, chhatri(q - vec2f(unit * 5.6, unit * 1.75), unit * 0.40));
    away = min(away, chhatri(q - vec2f(unit * 7.1, unit * 1.75), unit * 0.52));
    // Battlements along the walls.
    let teeth = max(abs(fract(p.x / (unit * 0.30)) - 0.5) * unit * 0.30 - unit * 0.08, abs(q.y - unit * 1.88) - unit * 0.10);
    away = min(away, max(teeth, x - unit * 7.3));
    var glow = 0.0;
    if p.y < unit * 1.55 && p.y > unit * 0.15 && x < unit * 7.1 {
        glow = arches(p - vec2f(0.0, unit * 0.15), vec2f(unit * 0.62, unit * 0.74), vec2f(unit * 0.15, unit * 0.22), 1.0, 0.16);
    } else if p.y < unit * 2.95 && p.y > unit * 2.1 && x < unit * 4.1 {
        glow = arches(p - vec2f(0.0, unit * 2.1), vec2f(unit * 0.68, unit * 0.85), vec2f(unit * 0.17, unit * 0.27), 2.0, 0.10);
    } else if p.y > unit * 3.2 && p.y < unit * 4.05 && x < unit * 1.7 {
        glow = arches(p - vec2f(0.0, unit * 3.2), vec2f(unit * 0.62, unit * 0.85), vec2f(unit * 0.17, unit * 0.28), 3.0, 0.0);
    }
    // Lamps shine up the walls.
    let shade = exp(-fract(max(p.y, 0.0) / (unit * 1.6)) * 2.2);
    return Built(inside(away), glow, shade);
}

// Houses side by side, with snow on their roofs if there is any.
fn town(p: vec2f, unit: f32) -> Built {
    var all = Built(0.0, 0.0, 0.0);
    for (var row = 0; row < 2; row++) {
        let size = unit * mix(0.92, 1.12, f32(row));
        let shift = f32(row) * 3.7;
        let apart = size * 2.1;
        let cell = floor(p.x / apart + shift);
        let luck = chances(vec2f(cell, 3.0 + f32(row)));
        if abs((cell - shift + 0.5) * apart) > unit * 11.0 || luck.x < 0.10 { continue; }
        let half = size * (0.62 + 0.26 * luck.x);
        let walls = size * (0.95 + 0.85 * luck.y * f32(1 - row));
        let q = vec2f(p.x - (cell - shift + 0.5) * apart, p.y);
        // One of them is the church.
        let is_church = row == 0 && cell == 3.0;
        let steep = select(0.95, 0.9, is_church);
        let roof = max(q.y - walls - (half * 1.12 - abs(q.x)) * steep, walls - q.y);
        var away = min(box_(q - vec2f(0.0, walls * 0.5), vec2f(half, walls * 0.5)), roof * 0.72);
        var tower = 1e3;
        if is_church {
            let t = q - vec2f(half * 0.2, 0.0);
            tower = box_(t - vec2f(0.0, walls * 1.0), vec2f(size * 0.30, walls * 1.0));
            tower = min(tower, max(t.y - walls * 2.0 - (size * 0.36 - abs(t.x)) * 4.2, walls * 2.0 - t.y) * 0.24);
            away = min(away, tower);
        }
        let chimney = box_(q - vec2f(half * 0.55, walls + half * 0.62), vec2f(size * 0.09, size * 0.28));
        away = min(away, select(chimney, 1e3, is_church));
        let cover = inside(away);
        if cover <= 0.0 { continue; }
        let pane = vec2f(size * 0.11, size * 0.15);
        let each = vec2f(size * 0.42, size * 0.56);
        let cell_of = floor(q / each);
        let w = q - (cell_of + 0.5) * each;
        let is_wall = f32(q.y < walls * 0.97 && q.y > size * 0.12 && abs(q.x) < half * 0.86);
        let cross = step(size * 0.016, abs(w.x)) * step(size * 0.016, abs(w.y + size * 0.02));
        let glow = inside(box_(w, pane)) * cross * is_wall * step(0.32, chance2(cell_of + luck * 50.0));
        let snowy = f32(q.y > walls) * smoothstep(0.02, 0.0, abs(roof) / size - 0.10);
        all = Built(max(all.cover, cover), mix(all.glow, glow, cover), mix(all.shade, snowy, cover));
    }
    return all;
}

// A fir as large as the one in the living room, with snow on its branches and lamps all around it.
fn big_tree(back: vec3f, p: vec2f, high: f32, time: f32) -> vec3f {
    let y = p.y / high;
    var color = back;
    let x = p.x / high;
    // Its light falls onto everything around it.
    color += land.lamps.rgb * 0.20 * exp(-length((p - vec2f(0.0, high * 0.42)) / high * vec2f(1.7, 1.1)) * 2.6) * land.built.z;
    let to = vec2f(x, y - 0.955) / 0.040;
    color += vec3f(1.0, 0.72, 0.34) * (exp(-length(to) * 0.85) * 0.75 + exp(-length(to) * 0.24) * 0.11) * land.built.z;
    if y < -0.08 || y > 1.16 || abs(x) > 0.5 { return color; }
    color = over(color, vec3f(0.018, 0.010, 0.007), inside(box_(p - vec2f(0.0, high * 0.02), vec2f(high * 0.022, high * 0.08))));
    const LAYERS = 9;
    for (var i = 0; i < LAYERS; i++) {
        // From the lowest branches up, so that the upper ones hang over the lower ones.
        let t = f32(i) / f32(LAYERS);
        let top = 0.21 + t * 0.81;
        let deep = mix(0.26, 0.14, t);
        let wide = mix(0.36, 0.060, pow(t, 0.92));
        let down = (top - y) / deep;
        if down < -0.05 || down > 1.35 { continue; }
        let seed = f32(i) * 7.0;
        let s = x / wide;
        let needles = (noise(vec2f(x * 46.0 + seed, y * 9.0)) - 0.5) * 0.24 + (noise(vec2f(x * 120.0, y * 40.0 + seed)) - 0.5) * 0.13;
        // The branches bend down towards the outside, with tips here and there.
        let tips = abs(fract(s * 3.6 + chance(seed)) - 0.5) * 0.34;
        let lower = down - 0.98 + s * s * 0.10 + tips * 0.7 + needles;
        let outer = abs(s) - (0.05 + 0.95 * pow(clamp(down, 0.0, 1.0), 0.88)) + needles * 0.35;
        let away = max(max(lower * deep, outer * wide), -down * deep) * high;
        let cover = inside(away * 0.6);
        if cover <= 0.0 { continue; }
        let light = 0.40 + 0.60 * clamp(1.0 - down, 0.0, 1.0);
        var green = (land.trees.rgb * 3.2 + land.lamps.rgb * land.trees.rgb * 4.5) * light * (0.62 + 0.8 * noise(vec2f(x * 70.0, y * 60.0 - abs(x) * 60.0)));
        // Snow lies where a branch looks up.
        let grain = noise(vec2f(x * 34.0 + seed, y * 40.0 + abs(x) * 44.0)) * 0.65 + noise(vec2f(x * 90.0, y * 90.0 + abs(x) * 80.0)) * 0.35;
        let snowy = smoothstep(0.50, 0.66, grain + (0.42 - down) * 0.40) * land.mist.y;
        green = mix(green, vec3f(0.42, 0.52, 0.68), snowy * 0.75);
        green *= mix(1.0, 0.42, smoothstep(0.72, 0.25, 1.0 - abs(lower) * 6.0));
        color = over(color, green, cover);
    }
    // The lamps hang on chains that go around it.
    for (var row = 0; row < 9; row++) {
        let t = (f32(row) + 0.55) / 9.6;
        let wide = mix(0.315, 0.026, pow(t, 0.92));
        let count = max(floor(wide * 27.0), 1.0);
        let middle = 0.085 + t * 0.87;
        let place = clamp(floor((x / wide * 0.5 + 0.5) * count), 0.0, count - 1.0);
        for (var next = -1; next < 2; next++) {
            let k = place + f32(next);
            if k < 0.0 || k >= count { continue; }
            let luck = chances(vec2f(k, f32(row) + 11.0));
            let s = ((k + 0.5 + (luck.x - 0.5) * 0.4) / count) * 2.0 - 1.0;
            let lamp = vec2f(s * wide, middle - (1.0 - s * s) * 0.022 + s * 0.014 + (luck.y - 0.5) * 0.014);
            let away = length(vec2f(x, y) - lamp) * high;
            let on = 0.72 + 0.28 * sin(time * (0.5 + luck.y * 0.9) + luck.x * 30.0);
            let size = high * 0.0052;
            let bulb = exp(-pow(away / size, 2.0)) * 2.6 + exp(-away / (size * 3.4)) * 0.34;
            color += land.lamps.rgb * bulb * on;
        }
    }
    // The star.
    let angle = atan2(to.x, to.y);
    let ray = abs(fract(angle / TAU * 5.0 + 0.5) - 0.5) * TAU / 5.0;
    let edge = 0.42 / cos(ray - 0.94) * 0.92;
    let star = length(to) - max(edge * select(1.0, 1.0, ray < 0.63), 0.0) * 1.35;
    color = over(color, vec3f(1.5, 1.12, 0.55), inside(star * 0.040 * high));
    return color;
}

// Rockets that open one after another, high up and never many at once.
fn fireworks(p: vec2f, time: f32) -> vec3f {
    var light = vec3f(0.0);
    for (var i = 0; i < 6; i++) {
        let slow = 5.2 + f32(i) * 0.83;
        let turn = time / slow + f32(i) * 0.377;
        let t = fract(turn);
        let luck = chances(vec2f(floor(turn), f32(i) * 9.0));
        let more = chances(vec2f(floor(turn) + 40.0, f32(i) * 5.0));
        let size = mix(0.20, 0.44, luck.y);
        let middle = vec2f(land.way.w + (luck.x - 0.5) * 1.5, mix(0.28, 0.76, more.x));
        if t < 0.16 {
            // On its way up.
            let up = t / 0.16;
            let at = middle - vec2f((1.0 - up) * 0.05, pow(1.0 - up, 1.6) * 0.75);
            let to = p - at;
            light += vec3f(1.0, 0.74, 0.42) * exp(-abs(to.x) * 330.0) * step(to.y, 0.0) * exp(to.y * 20.0) * 0.8 * (1.0 - up * 0.6);
            continue;
        }
        let life = (t - 0.16) / 0.84;
        let to = p - middle + vec2f(0.0, life * life * 0.13);
        let away = length(to);
        let hue = more.y;
        let color = mix(mix(land.bright.rgb, land.bright_too.rgb, step(0.34, hue)), land.lamps.rgb, step(0.67, hue));
        let spread = 1.0 - exp(-life * 5.0);
        for (var shell = 0; shell < 3 && away < size * 1.25; shell++) {
            let count = 34.0 - f32(shell) * 9.0;
            let angle = atan2(to.y, to.x) / TAU * count + luck.x * 9.0 + f32(shell) * 0.4;
            let cell = floor(angle);
            let own = chances(vec2f(cell - count * floor(cell / count), f32(shell) + floor(turn)));
            let reach = size * spread * (1.0 - f32(shell) * 0.29) * (0.84 + 0.22 * own.x);
            let aside = (angle - cell - 0.5 - (own.y - 0.5) * 0.4) / count * TAU * away;
            let along = away - reach;
            // A short trail behind every spark.
            let trail = step(along, 0.0) * exp(along * mix(26.0, 60.0, life));
            let spark = exp(-abs(aside) * 360.0) * trail + exp(-(aside * aside + along * along) * 60000.0) * 1.8;
            let fades = pow(1.0 - life, 1.7) * (0.75 + 0.25 * sin(time * 17.0 + own.x * 60.0) * smoothstep(0.35, 0.8, life));
            light += mix(color, vec3f(1.0, 0.95, 0.86), 0.55 * exp(-life * 9.0)) * spark * fades * 1.5;
        }
        light += color * exp(-away / size * 3.0) * pow(1.0 - life, 3.0) * 0.12;
    }
    return light;
}

// Something that falls, from far away to right in front.
fn falling(back: vec3f, p: vec2f, time: f32) -> vec3f {
    var color = back;
    let kind = i32(land.falls_too.w);
    let count = select(select(4, 6, kind == 0), 3, kind == 3);
    for (var i = 0; i < count; i++) {
        let near = (f32(i) + 1.0) / f32(count);
        let zoom = select(mix(15.0, 3.1, pow(near, 0.7)), mix(9.0, 4.2, near), kind != 0);
        let speed = select(mix(0.05, 0.17, near), mix(0.030, 0.085, near), kind != 0);
        var q = p + vec2f(land.frame.z * 0.05 * near, land.frame.w * 0.02 * near);
        let gust = sin(time * 0.21 + f32(i)) * 0.35 + 0.8;
        if kind == 3 {
            q = q + vec2f(sin(time * 0.13 + f32(i) * 2.0) * 0.06, cos(time * 0.17 + f32(i)) * 0.03);
        } else {
            q += vec2f(-time * speed * 0.42 * gust, time * speed);
        }
        q = q * zoom + f32(i) * 11.7;
        let cell = floor(q);
        for (var next = 0; next < 4; next++) {
            // Those next to it can reach into this one.
            let part = q - cell;
            let other = cell + vec2f(f32(next & 1) * select(-1.0, 1.0, part.x > 0.5), f32(next >> 1) * select(-1.0, 1.0, part.y > 0.5));
            let luck = chances(other + f32(i) * 57.0);
            if luck.x > land.falls.w { continue; }
            let own = chances(other * 1.7 + 3.0);
            let sway = vec2f(sin(time * (0.5 + own.x) + own.y * 20.0), 0.6 * cos(time * (0.4 + own.y) + own.x * 20.0)) * 0.13;
            let to = (q - other - 0.28 - 0.44 * own - sway) / zoom;
            if kind == 0 {
                let size = mix(0.0024, 0.0085, near * near) * (0.6 + 0.8 * own.x);
                let blur = mix(1.0, 2.2, smoothstep(0.6, 1.0, near));
                let flake = exp(-dot(to, to) / (size * size) * (1.4 / blur)) / blur;
                color = over(color, land.falls.rgb, flake * mix(0.55, 0.85, near));
            } else if kind == 3 {
                let on = pow(max(sin(time * (0.45 + own.x * 0.5) + own.y * 30.0), 0.0), 2.0);
                let away = length(to);
                let low = smoothstep(land.ground.w + 0.35, land.ground.w - 0.15, p.y);
                color += land.falls.rgb * low * on * (exp(-pow(away / 0.0032, 2.0)) * 2.0 + exp(-away / 0.012) * 0.45);
            } else {
                // A petal or a leaf turns over while it falls, so it is wide and then narrow.
                let angle = time * (0.35 + own.x * 0.6) * select(-1.0, 1.0, own.y > 0.5) + own.x * 20.0;
                let turned = vec2f(to.x * cos(angle) - to.y * sin(angle), to.x * sin(angle) + to.y * cos(angle));
                let flip = 0.30 + 0.70 * abs(sin(time * (0.6 + own.y * 0.8) + own.y * 9.0));
                let size = mix(0.0075, 0.021, near) * (0.75 + 0.5 * own.x) * select(0.8, 1.0, kind == 2);
                let s = turned / size;
                let tip = select(s.x * 0.25, s.x * 0.45 * sign(s.x), kind == 2);
                let shape = length(vec2f(s.x * 0.62, s.y / flip * (1.05 + tip))) - 0.62;
                let blur = mix(0.10, 0.34, smoothstep(0.7, 1.0, near));
                let paint = mix(land.falls.rgb, land.falls_too.rgb, own.y) * (0.70 + 0.45 * flip);
                let vein = select(1.0, 0.84, kind == 2 && abs(s.y) < 0.05);
                color = over(color, paint * vein, smoothstep(blur, -blur, shape) * mix(0.85, 0.95, near));
            }
        }
    }
    return color;
}

// Lanterns of paper that rise into the night.
fn lanterns(back: vec3f, p: vec2f, time: f32) -> vec3f {
    var color = back;
    for (var i = 0; i < 11; i++) {
        let luck = chances(vec2f(f32(i), 71.0));
        let own = chances(vec2f(f32(i), 23.0));
        let near = 0.35 + 0.65 * own.x;
        let turn = fract(time * 0.0085 * (0.6 + near * 0.6) + luck.y);
        let x = land.way.w + (luck.x - 0.5) * 2.5 + sin(time * 0.12 + f32(i)) * 0.03 + turn * 0.12;
        let y = mix(land.ground.w - 0.02, 1.15, turn);
        let size = 0.030 * near;
        let to = (p - vec2f(x, y)) / size;
        let there = smoothstep(0.0, 0.10, turn);
        let wide = mix(0.52, 0.74, smoothstep(-1.0, 0.7, to.y));
        let shape = max(abs(to.x) - wide, abs(to.y) - 0.95) + smoothstep(0.5, 1.0, to.y) * 0.3 * abs(to.x);
        let flame = exp(-length(to - vec2f(0.0, -0.62)) * 1.5);
        let flicker = 0.9 + 0.1 * sin(time * 5.0 + f32(i) * 7.0);
        let paper = land.lamps.rgb * vec3f(0.95, 0.72, 0.55) * (0.38 + 1.5 * flame) * flicker;
        color = over(color, paper, inside(shape * size) * there);
        color += land.lamps.rgb * exp(-length(to) * 0.85) * 0.22 * there;
    }
    return color;
}

// Lamps of clay with a flame, that float on the water.
fn small_lamps(back: vec3f, p: vec2f, time: f32) -> vec3f {
    var color = back;
    for (var i = 0; i < 22; i++) {
        let luck = chances(vec2f(f32(i), 7.0));
        let own = chances(vec2f(f32(i), 91.0));
        let t = (f32(i) + 0.5) / 22.0;
        let deep = pow(t, 1.5);
        let y = land.mist.w - 0.055 - deep * (land.mist.w + 0.93);
        let size = mix(0.0055, 0.042, deep);
        let x = (luck.x - 0.5) * 2.0 * (land.frame.x + 0.1) + sin(time * 0.10 + own.x * 9.0) * 0.015 + land.frame.z * 0.03 * t;
        let bob = sin(time * 0.7 + own.y * 30.0) * size * 0.07;
        let to = (p - vec2f(x, y + bob)) / size;
        if abs(to.x) > 14.0 || abs(to.y) > 14.0 { continue; }
        let flicker = 0.88 + 0.12 * sin(time * 6.0 + own.x * 50.0) * sin(time * 3.7 + own.y * 20.0);
        // Its light on the water, drawn out towards whoever looks.
        let ripple = sin(to.y * 5.0 + time * 1.6 + own.x * 9.0) * 0.24;
        let below = step(to.y, 0.0) * exp(-abs(to.x + ripple) * 1.8) * exp(to.y * 0.42);
        color += land.lamps.rgb * below * 0.42 * flicker;
        let bowl = max(length(to * vec2f(1.0, 1.7) - vec2f(0.0, 0.35)) - 0.98, to.y - 0.24);
        color = over(color, vec3f(0.30, 0.095, 0.030) * (0.45 + 0.75 * smoothstep(-0.5, 0.25, to.y)), inside(bowl * size));
        let f = to - vec2f(sin(time * 2.6 + own.x * 40.0) * 0.05 * max(to.y, 0.0), 0.88);
        let flame = length(vec2f(f.x * (1.0 + 0.9 * smoothstep(-0.4, 0.8, f.y)) * 2.5, f.y)) - 0.64;
        color = over(color, mix(vec3f(1.9, 1.35, 0.62), vec3f(1.6, 0.62, 0.12), smoothstep(-0.35, 0.05, flame)), inside(flame * size));
        color += land.lamps.rgb * (exp(-length(f) * 0.95) * 0.40 + exp(-length(f) * 0.32) * 0.07) * flicker;
    }
    return color;
}

// Flowers in the grass, the closer the larger.
fn flowers(back: vec3f, p: vec2f, top: f32, time: f32) -> vec3f {
    var color = back;
    const ROWS = 11;
    for (var i = 0; i < ROWS; i++) {
        let t = (f32(i) + 0.4) / f32(ROWS);
        let size = mix(0.008, 0.088, pow(t, 1.9));
        let base = mix(top - 0.03, -1.16, pow(t, 1.25));
        let apart = size * 1.75;
        let q = (p.x - land.frame.z * 0.05 * t) / apart + f32(i) * 3.3;
        for (var next = -1; next < 2; next++) {
            let cell = floor(q) + f32(next);
            let luck = chances(vec2f(cell, f32(i) * 13.0));
            if luck.x > land.small.z { continue; }
            let own = chances(vec2f(cell + 9.0, f32(i) * 3.0));
            let wind = sin(time * 0.8 + cell * 0.7 + f32(i)) * 0.09 + sin(time * 0.31 + p.x * 1.5) * 0.08;
            let foot = vec2f((cell + 0.2 + 0.6 * own.x - f32(i) * 3.3) * apart + land.frame.z * 0.05 * t, base + (own.y - 0.5) * size * 0.9);
            let to = (p - foot) / size;
            if to.y < -0.6 || to.y > 3.6 { continue; }
            let bent = to.x - wind * to.y * to.y * 0.25;
            let stem = max(abs(bent) - 0.045, max(to.y - 1.9, -to.y - 0.6));
            let leaf_at = vec2f(abs(bent) - 0.18 - to.y * 0.13, to.y - 0.55);
            let leaf = length(leaf_at * vec2f(4.6, 1.0)) - 0.74;
            let green = mix(land.leaves.rgb, land.ground.rgb, 0.35) * (0.55 + 0.35 * to.y);
            color = over(color, green, max(inside(stem * size), inside(leaf * size * 0.35)));
            // Three petals that make a cup.
            let head = vec2f(bent, to.y - 2.25);
            let cup = length(vec2f(head.x, head.y * 0.80)) - 0.48;
            let crown = head.y - 0.30 - 0.22 * abs(fract(head.x * 2.1 + 0.5) - 0.5) * 2.0 * step(abs(head.x), 0.6);
            let bloom = max(cup, crown);
            var paint = mix(land.bright.rgb, land.bright_too.rgb, step(0.5, luck.y));
            paint = mix(paint, land.shine.rgb, step(0.84, luck.y) * 0.8);
            paint *= 0.62 + 0.45 * smoothstep(-0.5, 0.5, head.y) + 0.16 * cos(head.x * 9.0);
            color = over(color, paint * mix(0.75, 1.0, t), inside(bloom * size));
        }
    }
    return color;
}

fn ground_at(x: f32) -> f32 {
    return -0.62 + (wave(x * 0.8 + 2.0) - 0.5) * 0.16 + (wave(x * 2.3 + 8.0) - 0.5) * 0.03;
}

fn place(p_: vec2f, time: f32) -> vec3f {
    var p = p_;
    let water = land.mist.w;
    let has_water = land.mist.z > 0.0;
    var wet = 0.0;
    if has_water && p.y < water {
        // What stands in the water is upside down, and the waves pull it apart, the more the closer they are.
        let deep = water - p.y;
        let ripples = noise(vec2f(p.x * 5.0 / (0.25 + deep), log(deep + 0.02) * 22.0 + time * 0.5)) - 0.5;
        wet = smoothstep(0.0, 0.01, deep);
        p = vec2f(p.x + ripples * deep * 0.10, water + deep * 0.94 + ripples * deep * 0.22);
    }

    var color = sky(p, time);
    if land.built.w > 0.0 { color += fireworks(p, time) * land.built.w; }
    if land.small.y > 0.0 { color = lanterns(color, p, time); }

    let ridges = i32(land.far.w);
    let steep = land.near.w;
    let horizon = land.ground.w;
    let is_round = land.leaves.w > 0.5;
    for (var i = 0; i < ridges; i++) {
        let t = f32(i) / f32(max(ridges - 1, 1));
        // The closer, the more it moves with the pointer and when somebody comes in.
        let near = pow(t, 1.4);
        let x = (p.x - land.way.w) / (1.0 + 0.26 * near * land.way.y - 0.05 * near * (1.0 - land.way.x)) + land.way.w
            + land.frame.z * 0.045 * near + (1.0 - land.way.x) * 0.10 * near;
        let seed = f32(i) * 19.7 + land.small.w * 7.31;
        let often = mix(0.80, 1.7, t) * mix(0.75, 1.0, steep);
        let tall = mix(mix(0.36, 0.98, steep), mix(0.20, 0.26, steep), pow(t, 0.7));
        let base = horizon - near * (horizon + 0.60) - 0.02 - (1.0 - land.way.x) * 0.05 * near;
        let top = base + (ridge(x * often + seed, steep * (1.0 - t * 0.6)) - 0.40) * tall;
        let deep = top - p.y;
        var cover = inside(-deep * 0.75);
        var own = mix(land.far.rgb, land.near.rgb, pow(t, 0.8));
        if cover > 0.0 {
            if t < 0.75 && steep > 0.25 {
                // The sides of the rocks that look at the light, and snow on what is not too steep.
                let rough = smoothstep(0.25, 0.8, steep);
                let q = vec2f(x * 5.0 + seed, p.y * 8.0);
                let fold = cloudy(q + vec2f(deep * 6.0, 0.0));
                let toward = cloudy(q + vec2f(deep * 6.0, 0.0) + vec2f(-0.30 * side_of(x), -0.20));
                let facing = clamp((fold - toward) * 3.6 * rough + 0.45, 0.0, 1.0);
                let snowy = land.mist.y * smoothstep(0.30, 0.58, fold + 0.36 - deep * 0.60 / tall + facing * 0.12);
                let white = mix(land.far.rgb * 1.05, land.low.rgb * 0.70 + land.shine.rgb * 0.40, facing);
                own = mix(own * (0.72 + 0.6 * facing), white, snowy * 0.88);
            } else {
                own *= 0.88 + 0.24 * noise(vec2f(x * 9.0 + seed, p.y * 22.0));
            }
            // The light catches the upper edge on the side of the sun.
            let close = exp(-abs(x - land.orb.x) * 1.4);
            own += land.shine.rgb * exp(-max(deep, 0.0) * mix(60.0, 30.0, t)) * close * 0.22 * (1.0 - t * 0.55) * land.orb.w;
        }
        if t > 0.30 && land.trees.w > 0.0 {
            let size = mix(0.045, 0.21, pow(t, 1.7)) * land.trees.w;
            if deep > -size * 1.3 {
                own = mix(own, mix(land.trees.rgb, land.near.rgb, 0.4) * 0.6, smoothstep(0.0, size, deep));
                let wood = woods(vec2f(x, p.y), top + size * 0.02, size, f32(i) + 1.0, is_round);
                // The further away, the more air is in between.
                let air = land.mist.x * pow(1.0 - t, 0.8) * 0.72;
                own = mix(own, mix(wood.color, land.low.rgb * 0.72 + land.shine.rgb * 0.10 * land.orb.w, air), wood.cover);
                cover = max(cover, wood.cover);
            }
        }
        if cover > 0.0 {
            // Mist lies in the valleys, so a ridge is clear at the top and gone further down.
            let drift = 0.72 + 0.56 * noise(vec2f(x * 1.6 + time * 0.012 + seed, p.y * 5.0));
            let thick = land.mist.x * (1.0 - t * 0.62);
            let lost = clamp(smoothstep(-0.02, 0.34, deep) * thick * drift + thick * 0.16 * (1.0 - t), 0.0, 1.0);
            let white = land.low.rgb * 0.92 + land.shine.rgb * 0.16 * exp(-length(p - land.orb.xy) * 1.1) * land.orb.w;
            color = over(color, mix(own, white, lost), cover);
        }
        // The town and the palace stand on the ground between the last ridges.
        if i == ridges - 2 {
            let foot = vec2f(land.way.w, select(horizon - 0.30, water, has_water));
            let from_ = p - foot + vec2f(land.frame.z * 0.03, 0.0);
            if land.built.y > 0.0 { color = with_palace(color, from_); }
            if land.built.x > 0.0 { color = with_town(color, from_); }
            if has_water { break; }
        }
    }
    if wet > 0.0 {
        let deep = water - p_.y;
        let tint = mix(land.high.rgb * 0.75, land.low.rgb, 0.22);
        color = mix(color, mix(color * 0.62, tint, clamp(0.12 + deep * 0.42, 0.0, 0.62)), wet);
        // A line of light where the water begins.
        color += land.low.rgb * exp(-deep * 85.0) * 0.16;
    }
    return color;
}

fn with_palace(back: vec3f, p: vec2f) -> vec3f {
    let it = palace(p, 0.088);
    let wall = land.near.rgb * 0.9 + land.lamps.rgb * vec3f(0.30, 0.20, 0.15) * it.shade * 0.85;
    var color = back + land.lamps.rgb * 0.13 * exp(-max(length((p - vec2f(0.0, 0.2)) * vec2f(0.75, 1.6)) - 0.15, 0.0) * 3.0);
    color = over(color, wall, it.cover);
    return over(color, land.lamps.rgb * 1.25, it.glow * it.cover);
}

fn with_town(back: vec3f, p: vec2f) -> vec3f {
    let it = town(p, 0.085);
    let wall = mix(land.near.rgb * 0.55, vec3f(0.42, 0.51, 0.66) * 0.8, it.shade * land.mist.y);
    var color = back + land.lamps.rgb * 0.10 * exp(-max(length((p - vec2f(0.0, 0.08)) * vec2f(0.8, 2.4)) - 0.1, 0.0) * 4.0) * land.lamps.w;
    color = over(color, wall, it.cover);
    return over(color, land.lamps.rgb * 1.15, it.glow * it.cover * land.lamps.w);
}

fn finish(light: vec3f, at: vec2f) -> vec4f {
    // Everything up to a bright grey stays as it is, and the rest comes closer and closer to white.
    let knee = vec3f(0.55);
    let high = knee + (1.0 - knee) * tanh((light - knee) / (1.0 - knee));
    let eye = pow(clamp(select(light, high, light > knee), vec3f(0.0), vec3f(1.0)), vec3f(1.0 / 2.2));
    return vec4f(eye + (chance2(at + fract(land.frame.y) * 61.0) - 0.5) / 255.0, 1.0);
}

@fragment
fn picture(in: Corner) -> @location(0) vec4f {
    let time = land.frame.y;
    let zoom = 1.0 + 0.05 * (1.0 - land.way.x) - 0.10 * land.way.y;
    let middle = vec2f(land.way.w, land.ground.w * 0.5);
    let whole = vec2f(in.at.x * land.frame.x, in.at.y);
    let p = (whole - middle) * zoom + middle;
    var color = place(p, time);

    let ground = ground_at(p.x);
    if land.mist.z <= 0.0 {
        let cover = inside((p.y - ground) * 0.7);
        if cover > 0.0 {
            let deep = ground - p.y;
            let q = vec2f(p.x / (0.35 + deep), 1.0 / (0.12 + deep));
            let soft = cloudy(q * vec2f(1.8, 1.0)) - cloudy(q * vec2f(1.8, 1.0) + vec2f(0.18 * side_of(p.x), 0.16));
            var own = land.ground.rgb * (0.90 + soft * mix(0.8, 1.6, land.mist.y));
            // Snow glitters.
            let glitter = step(0.9965, chance2(floor(p * 260.0))) * land.mist.y;
            own += glitter * 0.22 * (0.5 + 0.5 * sin(time * 1.3 + p.x * 90.0));
            own += land.lamps.rgb * land.built.z * 0.30 * exp(-length((p - vec2f(land.way.w, ground)) * vec2f(1.5, 3.2)) * 1.7);
            // What has fallen so far lies there.
            if land.falls.w > 0.0 && land.falls_too.w > 0.5 && land.falls_too.w < 2.5 {
                let clear = smoothstep(0.02, 0.30, deep);
                own = mix(own, mix(land.falls.rgb, land.falls_too.rgb, noise(q * 5.0)) * 0.34, 0.45 * (1.0 - clear * 0.6));
                for (var i = 0; i < 3; i++) {
                    let z = 1.0 / (0.30 + deep);
                    let grid = mat2x2f(0.92, 0.39, -0.39, 0.92) * vec2f(p.x * z * 6.5, z * 9.0) * (1.0 + 0.43 * f32(i)) + f32(i) * 5.3;
                    let cell = floor(grid);
                    let luck = chances(cell + f32(i) * 31.0);
                    let to = grid - cell - 0.25 - 0.5 * luck;
                    let angle = luck.x * 40.0;
                    let turned = vec2f(to.x * cos(angle) - to.y * sin(angle), to.x * sin(angle) + to.y * cos(angle));
                    let away = length(turned * vec2f(1.0, 1.9)) - 0.22;
                    let paint = mix(land.falls.rgb, land.falls_too.rgb, luck.y) * (0.36 + 0.42 * luck.x);
                    own = over(own, paint, smoothstep(0.08, -0.08, away) * step(0.45, chance2(cell + 9.0)) * 0.85 * clear);
                }
            }
            own = mix(own, land.low.rgb, land.mist.x * 0.30 * exp(-deep * 7.0));
            color = over(color, own, cover);
        }
        if land.small.z > 0.0 { color = flowers(color, p, ground, time); }
    }
    if land.built.z > 0.0 {
        color = big_tree(color, p - vec2f(land.way.w, ground_at(land.way.w) - 0.03), 1.22 * land.built.z, time);
    }
    if land.small.x > 0.0 { color = small_lamps(color, p, time); }
    if land.falls.w > 0.0 { color = falling(color, p, time); }
    return finish(color, in.position.xy);
}
