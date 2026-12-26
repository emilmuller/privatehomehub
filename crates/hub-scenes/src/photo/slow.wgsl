// What changes softly from place to place, such as the wind and the mist. It is worked out on small sheets that have
// room for the whole photograph, because that takes a hundredth of the work and looks the same.

@group(0) @binding(1) var smoothly: sampler;
@group(0) @binding(2) var air: texture_2d<f32>;

// Something between 0 and 1.
fn soft(p: vec2f) -> f32 {
    let cell = floor(p);
    let f = p - cell;
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let above = mix(chance(cell), chance(cell + vec2f(1.0, 0.0)), u.x);
    let below = mix(chance(cell + vec2f(0.0, 1.0)), chance(cell + vec2f(1.0, 1.0)), u.x);
    return mix(above, below, u.y);
}

fn softer(p: vec2f) -> f32 {
    return soft(p) * 0.55 + soft(p * 2.1 + 11.3) * 0.29 + soft(p * 4.3 + 5.1) * 0.16;
}

fn sky(at: vec2f) -> vec3f {
    return textureSampleLevel(air, smoothly, at, 0.0).rgb;
}

// What moving curtains of light change about the sky. The stars stay, because there are none in this sky.
fn northern_lights(at: vec2f, life: f32) -> vec3f {
    let t = life * 0.05;
    let fold = soft(vec2f(at.x * 3.2 + t, at.y * 1.1 - t * 0.35)) - 0.5;
    let small_fold = soft(vec2f(at.x * 9.0 - t * 1.7, at.y * 1.7 + 4.0)) - 0.5;
    let lift = soft(vec2f(at.x * 2.4 - t * 0.8, at.y * 1.6 + 9.0)) - 0.5;
    let now = sky(at + vec2f(fold * 0.085 + small_fold * 0.022, lift * 0.035));
    // Rays run along the curtains, and whole curtains grow and fade.
    let ray = soft(vec2f((at.x + fold * 0.06) * 26.0 + t * 5.0, at.y * 1.3 - t));
    let glow = soft(vec2f(at.x * 3.0 - t * 1.4, at.y * 0.8 + t * 0.6));
    let night = vec3f(0.020, 0.090, 0.150);
    let light = max(now - night, vec3f(0.0)) * mix(0.72, 1.30, glow) * mix(0.90, 1.12, ray);
    return min(now, night) + light - sky(at);
}

// More mist than in the photograph above 0, and less below.
fn mist(at: vec2f, life: f32) -> f32 {
    let place = at * vec2f(shown.lies.y, 1.0);
    let slowly = vec2f(life * 0.016, life * 0.003);
    let thick = softer(place * vec2f(2.3, 4.2) - slowly * 2.3 + softer(place * 2.0 + slowly) * 0.8);
    return smoothstep(0.24, 0.76, thick) - 0.5;
}

// The light in the sky that comes and goes, how much more mist there is, or how late the clouds are here.
@fragment
fn in_the_air(corner: Corner) -> @location(0) vec4f {
    let life = shown.gives.w;
    if shown.air.x > 0.0 { return vec4f(northern_lights(corner.at, life) * shown.air.x, 0.0); }
    if shown.air.y > 0.0 { return vec4f(soft(corner.at * vec2f(2.6, 3.4)) * 0.9, 0.0, 0.0, 0.0); }
    if shown.air.z > 0.0 { return vec4f(mist(corner.at, life) * shown.air.z, 0.0, 0.0, 0.0); }
    return vec4f(0.0);
}

// How far the wind moves twigs, and how much brighter lamps are.
@fragment
fn in_the_wind(corner: Corner) -> @location(0) vec4f {
    let life = shown.gives.w;
    let at = corner.at;
    let gust = 0.35 + softer(vec2f(at.x * 1.1 - life * 0.11, life * 0.07));
    let wind = vec2f(soft(at * vec2f(6.0, 5.0) + vec2f(life * 0.42, life * 0.10)),
                     soft(at * vec2f(5.0, 7.0) + vec2f(3.0 - life * 0.30, 8.0 + life * 0.16))) - 0.5;
    // Neighbors do not flicker together.
    let flicker = mix(soft(vec2f(life * 1.4, 0.0)), soft(vec2f(life * 1.7, 9.0)), soft(at * vec2f(45.0, 30.0)));
    return vec4f(wind * vec2f(0.0042, 0.0026) * gust * shown.gives.y, flicker * shown.gives.z, 0.0);
}
