// What is behind the clouds: the air, the sun and the moon. The stars come on top of it.
@group(0) @binding(1) var airs: texture_2d<f32>;
@group(0) @binding(2) var edge: sampler;
@group(0) @binding(3) var block: texture_3d<f32>;
@group(0) @binding(4) var around: sampler;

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
        let n = vec3f(on_moon, sqrt(max(1.0 - r * r, 0.0)));
        // Lit from the side at first, and from the front when it is full.
        let phase = acos(clamp(1.0 - 2.0 * view.moon.z, -1.0, 1.0));
        let from_ = vec3f(cos(view.moon.w) * sin(phase), sin(view.moon.w) * sin(phase), -cos(phase));
        let lit = smoothstep(-0.03, 0.16, dot(n, from_));
        let seas = textureSampleLevel(block, around, vec3f(on_moon * 0.17 + 0.23, 0.62), 0.0).b;
        let ground = mix(0.62, 1.0, smoothstep(0.40, 0.62, seas));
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
