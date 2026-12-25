// A photograph in which only that moves what moved when it was taken: the sky behind everything, water, twigs and lamps.
// Everything else stays exactly as the camera saw it.

struct Shown {
    // The part of the photograph to be seen: where it begins, and how large it is.
    part: vec4f,
    // How much there is of northern lights, clouds, mist and snow.
    air: vec4f,
    // How much water, twigs and lamps move, and how long already.
    gives: vec4f,
    // How far down the water begins, and how wide the photograph is for its height.
    lies: vec4f,
}

@group(0) @binding(0) var<uniform> shown: Shown;
@group(0) @binding(1) var smoothly: sampler;
@group(0) @binding(2) var photo: texture_2d<f32>;
@group(0) @binding(3) var air: texture_2d<f32>;
@group(0) @binding(4) var parts: texture_2d<f32>;

struct Corner {
    @builtin(position) place: vec4f,
    @location(0) at: vec2f,
}

@vertex
fn corner(@builtin(vertex_index) index: u32) -> Corner {
    let at = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return Corner(vec4f(at.x * 2.0 - 1.0, 1.0 - at.y * 2.0, 0.0, 1.0), at);
}

fn chance(cell: vec2f) -> f32 {
    var p = fract(vec3f(cell.xyx) * 0.1031);
    p += dot(p, p.yzx + 33.33);
    return fract((p.x + p.y) * p.z);
}

fn chances(cell: vec2f) -> vec2f {
    return vec2f(chance(cell), chance(cell + 71.7));
}

// Something between 0 and 1 that changes softly from place to place.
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

// What clouds change about the sky as the wind takes them along. They begin again now and then, each part of the sky at
// another time, and fade into themselves meanwhile.
fn clouds(at: vec2f, life: f32) -> vec3f {
    let lasts = 56.0;
    let wind = vec2f(0.0017, -0.0001) * lasts;
    let turn = life / lasts + soft(at * vec2f(2.6, 3.4)) * 0.9;
    let first = fract(turn);
    let second = fract(turn + 0.5);
    let share = smoothstep(0.0, 1.0, abs(first * 2.0 - 1.0));
    return mix(sky(at - wind * (first - 0.5)), sky(at - wind * (second - 0.5)), share) - sky(at);
}

// How much the surface leans to the side here, from about -1 to 1. Waves far away look small.
fn waves(at: vec2f, life: f32) -> vec2f {
    let down = max(at.y - shown.lies.x, 0.0);
    let far = 1.0 / (down + 0.045);
    let place = vec2f((at.x - 0.5) * shown.lies.y * far * 2.2, far * 5.0);
    let one = vec2f(soft(place * 1.3 + vec2f(life * 0.22, life * 0.55)), soft(place * 1.3 + vec2f(7.7, 3.1 + life * 0.5)));
    let two = vec2f(soft(place * 3.1 - vec2f(life * 0.45, life * 0.6)), soft(place * 3.1 + vec2f(2.3 - life * 0.4, 9.4)));
    // They are gone where they would be smaller than a pixel.
    return ((one - 0.5) * 1.2 + (two - 0.5) * 0.8) * smoothstep(0.0, 0.03, down);
}

fn snow(at: vec2f, life: f32, much: f32) -> f32 {
    var light = 0.0;
    for (var layer = 0; layer < 6; layer++) {
        let near = f32(layer) / 5.0;
        let many = mix(30.0, 5.0, sqrt(near));
        // Flakes close by fall faster through the picture, and are out of focus.
        let gust = (soft(vec2f(life * 0.05 + near * 9.0, near * 31.0)) - 0.5) * 0.9;
        let falls = vec2f(life * mix(0.008, 0.030, near) + gust * mix(0.02, 0.09, near), -life * mix(0.022, 0.115, near));
        let p = (at * vec2f(shown.lies.y, 1.0) + falls) * many + near * 57.0;
        let cell = floor(p);
        let luck = chances(cell);
        let more = chances(cell + 19.0);
        if more.x > 0.42 * much { continue; }
        let sway = 0.12 * sin(life * (0.5 + luck.y) + luck.x * 40.0);
        let middle = vec2f(0.28 + 0.44 * luck.x + sway, 0.25 + 0.5 * luck.y);
        let size = mix(0.030, 0.095, near) * (0.65 + 0.7 * more.y);
        let away = length(p - cell - middle) / size;
        let edge = mix(0.55, 0.75, near);
        light += (1.0 - smoothstep(1.0 - edge, 1.0 + edge * 0.6, away)) * mix(0.62, 0.17, near) * (0.6 + 0.4 * luck.y);
    }
    return min(light, 0.85);
}

@fragment
fn picture(corner: Corner) -> @location(0) vec4f {
    let life = shown.gives.w;
    let at = shown.part.xy + corner.at * shown.part.zw;
    let part = textureSampleLevel(parts, smoothly, at, 0.0).rgb;

    // Water shows what is above it from another angle with every wave, and twigs give way to the wind.
    var seen = at;
    var lean = vec2f(0.0);
    if shown.gives.x > 0.0 {
        lean = waves(at, life) * part.g;
        let reach = shown.gives.x * (0.25 + min((at.y - shown.lies.x) * 2.5, 1.0));
        seen += lean * vec2f(0.0035, 0.0130) * reach;
    }
    if shown.gives.y > 0.0 {
        let gust = 0.35 + softer(vec2f(at.x * 1.1 - life * 0.11, life * 0.07));
        let wind = vec2f(soft(at * vec2f(6.0, 5.0) + vec2f(life * 0.42, life * 0.10)),
                         soft(at * vec2f(5.0, 7.0) + vec2f(3.0 - life * 0.30, 8.0 + life * 0.16))) - 0.5;
        seen += wind * vec2f(0.0042, 0.0026) * gust * part.g * shown.gives.y;
    }
    // A little sharper than a screen would show it by itself.
    var color = textureSampleBias(photo, smoothly, seen, -0.6).rgb;

    if shown.gives.x > 0.0 {
        color *= 1.0 + lean.y * 0.16 * shown.gives.x;
    }
    if shown.air.x > 0.0 {
        // The glow along the horizon is brighter than the sky behind it as well, but only stars twinkle.
        let behind = sky(at);
        let stars = max(color - behind - 0.05, vec3f(0.0)) * (1.0 - smoothstep(0.22, 0.42, behind.g));
        let twinkle = chance(floor(at * vec2f(420.0, 280.0)));
        color += stars * part.r * (sin(life * (0.6 + twinkle * 1.7) + twinkle * 40.0) * 0.35);
        color += northern_lights(at, life) * part.r * shown.air.x;
        // The lake shows the same lights upside down.
        if part.g > 0.0 {
            let above = vec2f(seen.x, shown.lies.x * 2.0 - 0.09 - seen.y);
            color += northern_lights(above, life) * part.g * 0.62 * shown.air.x;
        }
    }
    if shown.air.y > 0.0 {
        color += clouds(at, life) * part.r * shown.air.y;
    }
    if shown.air.z > 0.0 {
        let place = at * vec2f(shown.lies.y, 1.0);
        let slowly = vec2f(life * 0.016, life * 0.003);
        let thick = softer(place * vec2f(2.3, 4.2) - slowly * 2.3 + softer(place * 2.0 + slowly) * 0.8);
        let more = (smoothstep(0.24, 0.76, thick) - 0.5) * part.r * shown.air.z;
        // More mist takes away what is behind it, and less brings it out.
        let veil = sky(at) * 1.10 + 0.015;
        color = mix(color, veil, max(more, 0.0));
        color += (color - veil) * max(-more, 0.0) * 0.45;
    }
    if shown.gives.z > 0.0 {
        // Neighbors do not flicker together, and what is white stays white.
        let flicker = mix(soft(vec2f(life * 1.4, 0.0)), soft(vec2f(life * 1.7, 9.0)), soft(at * vec2f(45.0, 30.0)));
        color *= 1.0 + part.b * flicker * shown.gives.z;
    }
    if shown.air.w > 0.0 {
        let flakes = snow(at, life, shown.air.w);
        color = mix(color, vec3f(0.83, 0.89, 0.97), flakes);
    }
    // So little noise that nobody sees it, but the sky gets no stripes.
    let grain = (chance(corner.place.xy) + chance(corner.place.yx + 13.0) - 1.0) / 255.0;
    return vec4f(clamp(color + grain, vec3f(0.0), vec3f(1.0)), 1.0);
}
