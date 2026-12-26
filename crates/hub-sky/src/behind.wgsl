// What is behind the clouds: the air, the northern lights, the sun and the moon. The stars come on top of it.
@group(0) @binding(1) var airs: texture_2d<f32>;
@group(0) @binding(2) var edge: sampler;
@group(0) @binding(3) var block: texture_3d<f32>;
@group(0) @binding(4) var around: sampler;
@group(0) @binding(5) var auroras: texture_2d<f32>;

// The dark plains of the moon, from the west to the east: where their middle is to the right and up, how wide they are,
// and how dark.
const SEAS = array(
    vec4f(-0.810, 0.259, 0.360, 0.80), // Oceanus Procellarum
    vec4f(-0.646, 0.616, 0.200, 0.70),
    vec4f(-0.575, -0.407, 0.125, 0.95), // Mare Humorum
    vec4f(-0.512, 0.105, 0.170, 0.70), // Mare Insularum
    vec4f(-0.433, -0.156, 0.160, 0.80), // Mare Cognitum
    vec4f(-0.259, -0.342, 0.190, 0.80), // Mare Nubium
    vec4f(-0.242, 0.559, 0.310, 1.00), // Mare Imbrium
    vec4f(-0.204, 0.839, 0.100, 0.60), // Mare Frigoris
    vec4f(0.018, 0.848, 0.100, 0.60),
    vec4f(0.242, 0.819, 0.090, 0.50),
    vec4f(0.068, 0.225, 0.090, 0.70), // Mare Vaporum
    vec4f(0.275, 0.454, 0.190, 1.00), // Mare Serenitatis
    vec4f(0.509, 0.156, 0.240, 1.00), // Mare Tranquillitatis
    vec4f(0.554, -0.259, 0.100, 0.85), // Mare Nectaris
    vec4f(0.773, -0.105, 0.180, 0.80), // Mare Fecunditatis
    vec4f(0.820, 0.292, 0.140, 1.00), // Mare Crisium
);
// Young craters with bright dust around them: where they are, how far the dust reaches, and how bright it is.
const CRATERS = array(
    vec4f(-0.140, -0.682, 0.34, 0.55), // Tycho
    vec4f(-0.337, 0.174, 0.13, 0.50), // Copernicus
    vec4f(-0.610, 0.139, 0.08, 0.45), // Kepler
    vec4f(-0.668, 0.407, 0.06, 0.60), // Aristarchus
);

fn on_ball(at: vec2f) -> vec3f {
    return vec3f(at, sqrt(max(1.0 - dot(at, at), 0.0)));
}

// How bright the ground of the moon is, from 0 to 1. `n` is a place on it, with its north upwards.
fn moon_ground(n: vec3f) -> f32 {
    let rough = textureSampleLevel(block, around, n * 0.31 + 0.5, 0.0).b - 0.5;
    let fine = textureSampleLevel(block, around, n * 0.93 + 0.2, 0.0).b - 0.5;
    var dark = 0.0;
    for (var i = 0; i < 16; i++) {
        let sea = SEAS[i];
        let away = length(n - on_ball(sea.xy)) + rough * 0.16 + fine * 0.07;
        dark = max(dark, sea.w * (1.0 - smoothstep(sea.z * 0.72, sea.z * 1.18, away)));
    }
    var ground = mix(0.90, 0.40, dark) + fine * 0.22 + rough * 0.12;
    for (var i = 0; i < 4; i++) {
        let crater = CRATERS[i];
        let way = n - on_ball(crater.xy);
        let away = length(way);
        let ray = textureSampleLevel(block, around, vec3f(normalize(way.xy + 1e-4) * 0.42 + 0.5, f32(i) * 0.21), 0.0).b;
        let dust = exp(-away / crater.z * 2.2) * mix(0.25, 1.0, smoothstep(0.42, 0.62, ray)) + exp(-away * away * 900.0);
        ground += dust * crater.w * 0.6;
    }
    return saturate(ground);
}

fn from_middle(at: vec2f, middle: vec2f) -> vec2f {
    return vec2f((at.x - middle.x) * aspect(), middle.y - at.y);
}

@fragment
fn behind(in: Corner) -> @location(0) vec4f {
    let up_ = up(in.at);
    var light = textureSampleLevel(airs, edge, vec2f(in.at.x, 1.0 - up_), 0.0).rgb;
    light = below_cover(light);
    // Even the darkest night has some light, and more of it when the moon is there.
    let moon_there = view.moon.z * smoothstep(-0.02, 0.12, view.horizon - view.moon.y);
    light += mix(vec3f(0.0120, 0.0200, 0.0440), vec3f(0.0022, 0.0042, 0.0130), pow(up_, 0.5)) * view.night * (1.0 + 1.6 * moon_there) * mix(1.0, 0.45, closed());
    // The milky way is there on nights without a moon.
    let band = vec2f(in.at.x * aspect() * 0.62 + in.at.y * 0.9 - 1.05, in.at.x * aspect() - in.at.y * 0.6);
    let dust = textureSampleLevel(block, around, vec3f(band.y * 0.22, band.x * 0.45, 0.35), 0.0).b;
    let milk = exp(-band.x * band.x * 16.0) * smoothstep(0.32, 0.75, dust);
    light += vec3f(0.013, 0.014, 0.021) * milk * view.night * (1.0 - 0.85 * moon_there) * smoothstep(0.05, 0.5, up_);

    if view.aurora.x > 0.0 { light += textureSampleLevel(auroras, edge, in.at, 0.0).rgb; }

    let is_above = step(in.at.y, view.horizon + 0.002);
    let to_sun = length(from_middle(in.at, view.sun.xy));
    let sun_up = smoothstep(-0.03, 0.02, view.sun.z);
    // Low, it is red and one can look into it.
    let sun_colour = mix(vec3f(1.0, 0.50, 0.16), vec3f(1.0, 0.94, 0.84), smoothstep(0.0, 0.35, view.sun.z));
    let strong = mix(3.0, 14.0, smoothstep(0.0, 0.3, view.sun.z)) * sun_up * (1.0 - closed());
    light += sun_colour * strong * smoothstep(0.027, 0.024, to_sun) * is_above;
    light += sun_colour * strong * (0.050 * exp(-to_sun * 17.0) + 0.012 * exp(-to_sun * 4.5)) * mix(0.4, 1.0, is_above);

    let on_moon = from_middle(in.at, view.moon.xy) / 0.030;
    let r = length(on_moon);
    if r < 1.08 && in.at.y < view.horizon {
        let n = on_ball(on_moon);
        // Lit from the side at first, and from the front when it is full.
        let phase = acos(clamp(1.0 - 2.0 * view.moon.z, -1.0, 1.0));
        let from_ = vec3f(cos(view.moon.w) * sin(phase), sin(view.moon.w) * sin(phase), -cos(phase));
        let lit = smoothstep(-0.03, 0.16, dot(n, from_));
        let leans = vec2f(sin(view.sun.w), cos(view.sun.w));
        let ground = moon_ground(vec3f(dot(n.xy, vec2f(leans.y, -leans.x)), dot(n.xy, leans), n.z));
        let whole = (1.0 - closed()) * (1.0 - smoothstep(1.0 - 0.0016 * 600.0 / view.size.y / 0.03, 1.0, r));
        let bright = mix(0.45, 1.5, view.night);
        // By day the dark part is as blue as the sky. By night the earth lights it a little.
        light = mix(light, light * mix(1.0, 0.7, view.night), whole);
        light += vec3f(1.0, 0.965, 0.90) * whole * (lit * ground * bright + 0.006 * view.night * ground);
    }
    let halo = exp(-r * 0.42) * 0.10 + exp(-r * 0.12) * 0.022;
    light += vec3f(0.62, 0.72, 1.0) * halo * moon_there * view.night * (1.0 - closed());
    return vec4f(light, 1.0);
}
