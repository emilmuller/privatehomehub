// The clouds: a layer that the light really goes through, and two thin ones far above it.
@group(0) @binding(1) var block: texture_3d<f32>;
@group(0) @binding(2) var around: sampler;
@group(0) @binding(3) var airs: texture_2d<f32>;
@group(0) @binding(4) var lights: texture_2d<f32>;
@group(0) @binding(5) var edge: sampler;
@group(0) @binding(6) var before: texture_2d<f32>;

const STEPS = 30;
const BASE = 1.0;

struct Layer {
    tall: f32,
    // Below this there is no cloud.
    least: f32,
    heavy: f32,
}

fn layer() -> Layer {
    let cover = view.clouds.x;
    var l: Layer;
    l.tall = mix(0.62, 1.15, cover) + 0.5 * view.falls.x;
    l.least = mix(0.76, 0.27, pow(cover, 0.75)) - 0.42 * smoothstep(0.68, 1.0, cover);
    l.heavy = mix(7.0, 11.0, cover) * (1.0 + 1.1 * view.clouds.w);
    return l;
}

fn density(p: vec3f, l: Layer, fine: bool) -> f32 {
    let h = (p.y - BASE) / l.tall;
    if h <= 0.0 || h >= 1.0 { return 0.0; }
    let cover = view.clouds.x;
    let q = vec3f(p.x + view.drift.x, p.y * 1.15, p.z + view.drift.y);
    let wide = textureSampleLevel(block, around, q * vec3f(0.043, 0.02, 0.043) + 0.31, 0.0).b;
    let body = textureSampleLevel(block, around, q * 0.185, 0.0).r;
    // Heaps have a flat ground and a round top, and a closed cover is flat on both sides.
    let shape = smoothstep(0.0, mix(0.16, 0.07, cover), h) * (1.0 - smoothstep(mix(0.28, 0.72, cover), 1.0, h));
    let much = (body * 0.72 + wide * 0.42) * mix(0.55 + 0.45 * shape, 1.0, 0.25);
    var d = saturate((much - l.least) / (1.0 - l.least)) * shape;
    if !fine || d <= 0.0 { return d * l.heavy; }
    let curl = vec3f(wide - 0.5, body - 0.5, 0.5 - wide) * 0.35;
    let detail = textureSampleLevel(block, around, q * 0.71 + curl + vec3f(0.0, -view.life * 0.003, 0.0), 0.0);
    let finer = textureSampleLevel(block, around, q * 2.3 - curl + vec3f(0.0, -view.life * 0.007, 0.0), 0.0);
    let bitten = mix(detail.g, 1.0 - detail.g, saturate(1.0 - h * 3.0)) * 0.62 + finer.g * 0.38;
    let bite = (1.0 - bitten) * mix(0.62, 0.30, cover);
    d = saturate((d - bite) / (1.0 - bite));
    return d * l.heavy;
}

// How much light goes on in a direction, for a haze that throws more of it forward.
fn thrown(towards: f32, g: f32) -> f32 {
    return (1.0 - g * g) / pow(1.0 + g * g - 2.0 * g * towards, 1.5);
}

fn air_from(at: vec2f) -> vec3f {
    return below_cover(textureSampleLevel(airs, edge, vec2f(at.x, 1.0 - up(at)), 0.0).rgb);
}

fn ray_to(at: vec2f) -> vec3f {
    let across = (at.x - 0.5) * aspect() * LENS;
    return normalize(vec3f(across, max(up(at) * view.horizon * LENS, 0.002), 1.0));
}

// The way that light comes from, for something at this place in the picture.
fn light_from(at: vec2f, height: f32) -> vec3f {
    let across = (at.x - 0.5) * aspect() * LENS;
    let up_ = max((view.horizon - at.y) * LENS, 0.0);
    return normalize(vec3f(across, max(up_, sin(height)) + 0.05, 1.0));
}

fn thin(at: vec2f, ray: vec3f, sky: vec3f, light: vec3f) -> vec4f {
    var color = vec3f(0.0);
    var through = 1.0;
    // The highest are ice, blown into feathers.
    if view.clouds.z > 0.01 {
        let p = ray.xz * (5.2 / (ray.y + 0.05)) + view.drift.zw;
        let bend = textureSampleLevel(block, around, vec3f(p * 0.021, 0.2), 0.0).b - 0.5;
        let q = vec2f(p.x * 0.35 + p.y * 0.12, p.y * 0.9 - p.x * 0.3) + bend * 2.4;
        let feathers = textureSampleLevel(block, around, vec3f(q * vec2f(0.028, 0.10), 0.7), 0.0).b * 0.62
            + textureSampleLevel(block, around, vec3f(q * vec2f(0.09, 0.42), 0.1), 0.0).b * 0.38;
        let least = mix(0.66, 0.30, view.clouds.z);
        let much = smoothstep(least, least + 0.42, feathers) * mix(0.35, 0.72, view.clouds.z);
        color = light * much;
        through = 1.0 - much;
    }
    // The ones in the middle look like many small ones, like sheep.
    if view.clouds.y > 0.01 {
        let p = ray.xz * (2.9 / (ray.y + 0.03)) + view.drift.xy * 0.6;
        let sheep = textureSampleLevel(block, around, vec3f(p * 0.115, 0.45), 0.0);
        let wide = textureSampleLevel(block, around, vec3f(p * 0.031, 0.9), 0.0).b;
        let least = mix(0.74, 0.22, view.clouds.y);
        let much = smoothstep(least, least + 0.30, sheep.g * 0.55 + wide * 0.55) * mix(0.55, 0.9, view.clouds.y);
        let dark = smoothstep(least + 0.1, least + 0.55, sheep.g * 0.55 + wide * 0.55);
        let lit = mix(light * 1.05, light * 0.35 + sky * 0.5, dark * 0.75);
        color = lit * much + color * (1.0 - much);
        through *= 1.0 - much;
    }
    return vec4f(color, through);
}

@fragment
fn clouds(in: Corner) -> @location(0) vec4f {
    let l = layer();
    let ray = ray_to(in.at);
    let behind = air_from(in.at);
    let top = textureSampleLevel(airs, edge, vec2f(0.5, 0.12), 0.0).rgb;
    let low = textureSampleLevel(airs, edge, vec2f(0.5, 0.93), 0.0).rgb;

    // By night the moon does what the sun does by day.
    let moonlight = vec3f(0.50, 0.62, 0.92) * 0.20 * view.moon.z * smoothstep(-0.02, 0.12, view.horizon - view.moon.y) * view.night;
    let sun_low = textureLoad(lights, vec2i(0, 0), 0).rgb;
    let sun_high = textureLoad(lights, vec2i(1, 0), 0).rgb;
    let is_moon = view.night > 0.5;
    let from_ = select(light_from(view.sun.xy, view.sun.z), light_from(view.moon.xy, 0.5), is_moon);
    // Through a closed cover the light comes from everywhere, and has lost its colour.
    let lost = closed();
    var shine = select(sun_low, moonlight, is_moon);
    shine = mix(shine, dot(shine, vec3f(0.33)) * mix(vec3f(0.92, 1.0, 1.10), vec3f(0.60, 0.86, 1.45), view.night) * mix(0.62, 0.26, view.clouds.w), lost);
    let towards = dot(ray, from_);
    let glow = mix(mix(thrown(towards, 0.62), thrown(towards, -0.22), 0.45), 0.85, lost * 0.8);

    let dark_sky = vec3f(0.013, 0.021, 0.042) * view.night;
    let zenith = below_cover(top) * 1.7 + dark_sky;
    let ground = below_cover(low) * 0.42 + dark_sky * 0.6;

    let around_sun = 1.0 + 1.6 * pow(saturate(towards), 12.0);
    let high = thin(in.at, ray, top + dark_sky, (sun_high * 1.35 + moonlight * 1.2) * around_sun + zenith * 0.55);

    // Every dot begins somewhere else, and from one picture to the next as well. So the steps cannot be seen.
    let chance = fract(52.9829189 * fract(dot(in.position.xy, vec2f(0.06711056, 0.00583715))) + view.life * 7.31);
    let near = BASE / ray.y;
    let far = min((BASE + l.tall) / ray.y, near + 5.5);
    let step = (far - near) / f32(STEPS);
    var color = vec3f(0.0);
    var through = 1.0;
    var deep = 0.0;
    var weight = 0.0;
    if near < 34.0 && view.clouds.x > 0.005 {
        for (var i = 0; i < STEPS; i++) {
            let s = near + step * (f32(i) + chance);
            let p = ray * s;
            let d = density(p, l, true);
            if d <= 0.001 { continue; }
            // Towards the light, in steps that get longer.
            var above = 0.0;
            var reach = 0.055;
            var q = p;
            for (var n = 0; n < 5; n++) {
                q += from_ * reach;
                above += density(q, l, n < 2) * reach;
                reach *= 1.75;
            }
            // Light that was turned around many times inside gets further than light that goes straight.
            let straight = exp(-above * 1.1) + 0.42 * exp(-above * 0.28) + 0.13 * exp(-above * 0.07);
            let powder = 1.0 - 0.55 * exp(-d * 0.55);
            let h = saturate((p.y - BASE) / l.tall);
            var lit = shine * straight * powder * glow * 1.35 + mix(ground, zenith, 0.25 + 0.75 * h) * (0.34 + 0.5 * h) * exp(-above * 0.10);
            // A closed cover is lighter where it is thin, in patches and rolls.
            let q2 = vec3f(p.x + view.drift.x, p.y, p.z + view.drift.y);
            let patches = textureSampleLevel(block, around, q2 * vec3f(0.21, 0.1, 0.30) + 0.13, 0.0);
            let rolls = textureSampleLevel(block, around, q2 * vec3f(0.62, 0.4, 0.75) + 0.57, 0.0);
            let shade = smoothstep(0.28, 0.74, patches.b * 0.62 + rolls.g * 0.42);
            lit *= mix(1.0, mix(0.50, 1.75, shade), lost);
            let flash = view.flash.y * exp(-6.0 * abs(in.at.x - view.flash.x)) * vec3f(0.75, 0.82, 1.0) * (0.3 + 0.7 * d / l.heavy);
            let stays = exp(-d * step);
            color += through * (1.0 - stays) * (lit + flash * 2.6);
            deep += through * (1.0 - stays) * s;
            weight += through * (1.0 - stays);
            through *= stays;
            if through < 0.015 { through = 0.0; break; }
        }
    }
    // A closed cover reaches down to the horizon.
    let reaches = lost * smoothstep(18.0, 32.0, near);
    color += through * reaches * (shine * 0.42 + mix(ground, zenith, 0.35) * 0.40);
    through *= 1.0 - reaches;
    // Far away everything takes the colour of the air.
    let away = deep / max(weight, 1e-4);
    let clear = exp(-max(away - 1.5, 0.0) * mix(0.050, 0.075, view.falls.x));
    color = mix(mix(behind + dark_sky, color, lost) * (1.0 - through), color, clear);
    let all = vec4f(color + high.rgb * through, through * high.a);
    let was = textureLoad(before, vec2i(in.position.xy), 0);
    return mix(was, all, view.anew);
}
